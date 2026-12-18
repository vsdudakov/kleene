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

/// The first word and nothing after it: how long a dictation waits for some (it may have been misheard).
const WORD_ALONE: Duration = Duration::from_secs(30);
/// How long a key that sends waits after it is pressed, and after the last speech: more than the pause that ends a
/// piece of speech ([`super::vad`]).
/// A question with no answer is asked again after this, once, then it is a no.
const ASK_WAITS: Duration = Duration::from_secs(60);
/// How long after its own words they can still come back through the microphone.
const ECHO: Duration = Duration::from_secs(4);
/// What is recognised this soon after it fell silent was said over its own voice.
/// For how long after its voice a request may begin without the first word, and for how long such a request waits
/// for more words before it is dropped.
const FOLLOW: Duration = Duration::from_secs(20);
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

/// Words the system's recognition is told to expect, in the voice's language.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn terms(lang: &str) -> impl Iterator<Item = &'static str> {
    const TRADE: &str = "Blender, Unity, git, commit, push, main, pull request, README, changelog, JavaScript, TypeScript, \
                         Python, Rust, cargo, React, Node, npm, Docker, backend, deploy";
    let own = tr(
        lang,
        "Клод, Кодекс, код-ревью, проревьюй, закоммить, запушь, задеплой, отрефактори, сделай ревью, запусти тесты",
        "Claude, Codex, code review, refactor, review the last commit, run the tests",
    );
    TRADE.split(", ").chain(own.split(", "))
}

/// What a model is told about being talked to by voice, in `lang`: the dictated message's note, as the bench
/// gives it too. What is said aloud is in that language: the speech says no other.
pub fn spoken(lang: &str) -> String {
    let language = tr(lang, "Russian", "English");
    // (Russian has the speaker's gender in its past tense, and the system's voice may be a woman's.)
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
    fn play(&mut self, sound: Sound);
    /// Says a text after what is being said; [`Talk::spoken`] is called when all of it has sounded.
    fn say(&mut self, text: &str);
    /// Silence now.
    fn hush(&mut self);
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
    done: bool,
    at: Instant,
    /// Begun by the first word (not by speech over its voice or right after it).
    named: bool,
    /// When its last words were heard.
    last: Instant,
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
    /// A dictation began while a run was at work: it is a message to that run.
    at_work: bool,
    /// The loudness of the last pieces that began a request.
    own: Vec<f32>,
    level: Option<f32>,
    /// The language it speaks and is spoken to in (`en`, `ru`).
    lang: &'static str,
}

pub fn plain(text: &str) -> String {
    let lower = text.to_lowercase().replace('ё', "е");
    let spaced: String = lower.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_one_of(p: &str, phrases: &[&str]) -> bool {
    phrases.contains(&p)
}

/// What stood before the last word, without the comma that parted them.
fn without_comma(said: &str) -> &str {
    said.trim_end_matches(|c: char| c.is_whitespace() || c == ',')
}

/// Whether the voice takes `p` (plain) for a command, a yes or a no, so that it cannot be one of its two words.
pub(super) fn reserved(p: &str) -> bool {
    [STOP, CANCEL, REPEAT, MORE, NEW].iter().any(|its| is_one_of(p, its)) || says_yes(p) || says_no(p)
}

/// Whether `p` (plain), said while a run is at work, asks how it goes.
fn asks_of_work(p: &str) -> bool {
    p.split(' ').count() <= 5 && ASKS_HOW.iter().chain(OF_THE_WORK).any(|asked| p.contains(asked))
}

const STOP: &[&str] = &["стоп", "хватит", "тихо", "замолчи", "помолчи", "stop"];
const CANCEL: &[&str] = &["отмена", "отмени", "отменить", "отбой", "cancel"];
/// Asked while a run goes on: what it is doing is said.
/// Whether `text` asks how the work goes («что ты делаешь?», «как успехи»).
pub fn asks_how(text: &str) -> bool {
    let p = plain(text);
    ASKS_HOW.iter().any(|asked| p.contains(asked))
}

/// How the agents a request was handed out to stand: said to one who asks, and every minute.
pub fn agents_progress(done: usize, all: usize, lang: &str) -> String {
    if lang != "ru" {
        return format!("Agents at work: {done} of {all} done.");
    }
    format!("Работают агенты: готово {done} из {all}.")
}

/// What is said of the work that goes on in the background, to one who asks.
pub fn background(agents: usize, lang: &str) -> String {
    if lang != "ru" {
        let word = if agents == 1 { "agent is" } else { "agents are" };
        return format!("{agents} {word} at work in the background.");
    }
    let word = match (agents % 10, agents % 100) {
        (1, n) if n != 11 => "агент работает",
        (2..=4, n) if !(12..=14).contains(&n) => "агента работают",
        _ => "агентов работают",
    };
    format!("В фоне {agents} {word}.")
}

const ASKS_HOW: &[&str] = &[
    "что ты делаешь",
    "что делаешь",
    "чем занят",
    "как дела",
    "что там",
    "как успехи",
    "долго еще",
    "ты тут",
    "статус",
];
/// Said of the work while it goes on: an answer is how it stands.
const OF_THE_WORK: &[&str] = &["ревью", "процесс", "готово", "закончил", "сколько", "когда", "работаешь", "агент"];
const REPEAT: &[&str] = &["повтори", "повтори пожалуйста", "еще раз", "повтори еще раз", "repeat", "say it again"];
const MORE: &[&str] =
    &["подробнее", "подробней", "расскажи подробнее", "прочитай целиком", "читай целиком", "more", "tell me more"];
const NEW: &[&str] = &["новая сессия", "новый разговор", "начни заново", "начни сначала", "new session", "start over"];

/// Words that make an answer no yes, as they are after [`plain`] (`don't` is `don t`).
const NEGATIONS: &[&str] = &[
    "нет",
    "не",
    "нельзя",
    "стоп",
    "отмена",
    "отмени",
    "подожди",
    "no",
    "not",
    "don",
    "dont",
    "t",
    "never",
    "nope",
    "deny",
    "stop",
    "cancel",
    "wait",
];

fn says_yes(p: &str) -> bool {
    let first = p.split(' ').next().unwrap_or_default();
    [
        "да",
        "ага",
        "угу",
        "конечно",
        "можно",
        "давай",
        "окей",
        "ок",
        "yes",
        "yeah",
        "yep",
        "sure",
        "okay",
        "ok",
        "allow",
        "подтверждаю",
    ]
    .contains(&first)
        || first.starts_with("разреш")
}

fn says_no(p: &str) -> bool {
    let first = p.split(' ').next().unwrap_or_default();
    ["нет", "нельзя", "стоп", "отмена", "no", "nope", "deny", "don", "dont", "never", "stop", "cancel"].contains(&first)
        || first.starts_with("запрет")
        || first.starts_with("отказ")
        || ["не надо", "не нужно", "не разрешаю"].iter().any(|n| p == *n || p.starts_with(&format!("{n} ")))
}

/// What the recognition makes up out of noise (its training's subtitles),
/// what has no word in it, and a sound it names instead of words, in
/// capitals («ДИНАМИЧНАЯ МУЗЫКА»: two words and more, «README» alone is a word said).
pub fn made_up(text: &str) -> bool {
    let lower = text.to_lowercase();
    if ["субтитр", "продолжение следует", "спасибо за просмотр", "подписывайтесь", "dimatorzok"]
        .iter()
        .any(|m| lower.contains(m))
    {
        return true;
    }
    // («Редактор А. Сёмкин, корректор А. Егорова» is a word and an initial: «открой в редакторе» is the user's own.)
    let words: Vec<&str> = text.split_whitespace().collect();
    let credited = words.windows(2).any(|w| {
        let role = w[0].to_lowercase();
        let mut initial = w[1].chars();
        (role.ends_with("редактор") || role.ends_with("корректор"))
            && matches!((initial.next(), initial.next()), (Some(c), Some('.')) if c.is_uppercase())
    });
    credited
        || !text.chars().any(char::is_alphabetic)
        || (!text.chars().any(char::is_lowercase) && plain(text).contains(' '))
}

/// A name at the start of what was heard, as the recognition writes it:
/// whether it is Codex's, and where what follows it begins.
pub fn name(text: &str) -> Option<(bool, usize)> {
    let skip = |from: usize, set: &dyn Fn(char) -> bool| {
        text[from..].char_indices().find(|(_, c)| !set(*c)).map_or(text.len(), |(i, _)| from + i)
    };
    let word = |from: usize| {
        let end = skip(from, &|c| c.is_alphabetic());
        (text[from..end].to_lowercase(), end)
    };
    let mut at = skip(0, &|c| c.is_whitespace() || ",.!?…-".contains(c));
    let (mut token, mut end) = word(at);
    if ["эй", "хей", "окей", "ок", "hey", "okay", "ok"].contains(&token.as_str()) {
        let after = skip(end, &|c| c.is_whitespace() || c == ',');
        if after > end {
            at = after;
            (token, end) = word(at);
        }
    }
    if text[end..].chars().next().is_some_and(char::is_numeric) {
        return None;
    }
    let stem = |stems: &[&str], more: usize| {
        stems.iter().any(|s| token.strip_prefix(s).is_some_and(|rest| rest.chars().count() <= more))
    };
    // («Плод» and «флот»: «Клод» right after «Клини», as Parakeet and macOS were seen to write it.)
    let claude = stem(&["клод", "клоуд", "клауд"], 2)
        || ["клот", "плод", "флот", "claude", "cloud", "claud", "clot", "klod"].contains(&token.as_str())
        || (token.starts_with("clod") && token[3..].chars().all(|c| c == 'd'));
    let codex = stem(&["кодекс", "кодэкс"], 2) || ["кодакс", "codex"].contains(&token.as_str());
    if !claude && !codex {
        return None;
    }
    Some((codex, skip(end, &|c| c.is_whitespace() || ",.!?:;…-".contains(c))))
}

fn short(text: &str, most: usize, lang: &str) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let cut: String = text.chars().take(most).collect();
    let cut = cut.rsplit_once(char::is_whitespace).map_or(cut.as_str(), |(head, _)| head);
    format!("{}{}", cut.trim_end(), tr(lang, " и так далее", " and so on"))
}

/// An answer without its fenced code: `with` stands where each block was.
fn without_code(answer: &str, with: &str) -> String {
    let mut out = String::new();
    for (i, part) in answer.split("```").enumerate() {
        out.push_str(if i % 2 == 0 { part } else { with });
    }
    out
}

fn say_blocks(answer: &str) -> (Vec<String>, String) {
    let (mut blocks, mut rest, mut left) = (Vec::new(), String::new(), answer);
    while let Some(start) = left.find("<say>") {
        rest.push_str(&left[..start]);
        let after = &left[start + 5..];
        let Some(end) = after.find("</say>") else {
            left = after;
            break;
        };
        let block = after[..end].trim();
        if !block.is_empty() {
            blocks.push(block.to_string());
        }
        rest.push(' ');
        left = &after[end + 6..];
    }
    rest.push_str(left);
    (blocks, rest)
}

/// What of an answer is said: its last `<say>` block (a reply that is all of the work has the one that begins it and
/// the one that ends it, and the second says what the first did); without one, its first paragraph that is not code.
pub fn said(answer: &str, lang: &str) -> String {
    let answer = &without_aside(answer);
    let (blocks, _) = say_blocks(answer);
    if let Some(last) = blocks.last() {
        return last.clone();
    }
    if let Some(report) = findings(answer, lang) {
        return report;
    }
    let prose = unmarked(&without_code(answer, " "));
    let first = prose.split("\n\n").map(str::trim).find(|p| p.chars().any(char::is_alphabetic));
    first.map_or_else(
        || tr(lang, "Готово.", "Done.").to_string(),
        |p| short(&p.split_whitespace().collect::<Vec<_>>().join(" "), 300, lang),
    )
}

/// A report of findings (a review's), as a person is told of one: how many, in which files, and that
/// the list is on the screen. The report is the program's, with no words written for the voice, and
/// was read from its first mark: "- **bug** `crates/kleene/src/settings.rs:254`…".
fn findings(answer: &str, lang: &str) -> Option<String> {
    let places: Vec<&str> = answer
        .lines()
        .map(|l| l.trim_start().trim_start_matches(['-', '•', '*', ' ']))
        .filter_map(|l| {
            let l = l.trim_start_matches("**");
            let rest = ["bug", "risk", "security", "performance", "test", "style", "question"]
                .iter()
                .find_map(|kind| l.strip_prefix(kind))?;
            let rest = rest.trim_start_matches("**").trim_start().trim_start_matches('`');
            let place = rest.split(['`', ' ']).next()?;
            (place.contains('.') || place.contains('/')).then_some(place)
        })
        .collect();
    if places.is_empty() {
        return None;
    }
    let mut files: Vec<&str> = Vec::new();
    for place in &places {
        let file = place.split(':').next().unwrap_or(place).rsplit('/').next().unwrap_or(place);
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let count = |n: usize, one: &str, few: &str, many: &str| {
        let word = match (n % 10, n % 100) {
            (1, r) if r != 11 => one,
            (2..=4, r) if !(12..=14).contains(&r) => few,
            _ => many,
        };
        format!("{n} {word}")
    };
    let named = files.iter().take(3).map(|f| spoken_file(f, lang)).collect::<Vec<_>>().join(", ");
    if lang != "ru" {
        let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
        let more = if files.len() > 3 { " and others" } else { "" };
        return Some(format!(
            "The review is done: {} in {}. They are {named}{more}. The list is on the screen; say \"more\" and I will read it.",
            plural(places.len(), "finding"),
            plural(files.len(), "file"),
        ));
    }
    let more = if files.len() > 3 { " и других" } else { "" };
    Some(format!(
        "Ревью готово: {} в {}. Это {named}{more}. Список на экране; скажи «подробнее», и я прочитаю.",
        count(places.len(), "замечание", "замечания", "замечаний"),
        count(files.len(), "файле", "файлах", "файлах"),
    ))
}

/// A file's name as it is said: without its extension's dot read as the end of a sentence.
fn spoken_file(name: &str, lang: &str) -> String {
    name.replace('.', tr(lang, " точка ", " dot ")).replace('_', " ")
}

/// Text without the marks of its layout, which are for the eye: `**bold**`, a list's dash, a heading's
/// hashes, a table's bars, the quotes of code, and a path cut to its file's name.
fn unmarked(text: &str) -> String {
    text.lines()
        .map(|line| {
            let line = line.trim_start().trim_start_matches(['#', '>', '-', '•', '*']).trim_start();
            line.split(' ')
                .map(|word| {
                    let bare = word.replace("**", "").replace(['`', '|'], "");
                    match bare.rsplit_once('/') {
                        Some((_, name)) if !bare.contains("://") && name.contains('.') => {
                            name.split(':').next().unwrap_or(name).to_string()
                        }
                        _ => bare,
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The whole of an answer as it can be read aloud: code is named, not read.
fn whole(answer: &str, lang: &str) -> String {
    let answer = &without_aside(answer);
    let (_, rest) = say_blocks(answer);
    unmarked(&without_code(&rest, tr(lang, " Здесь блок кода. ", " Here is a block of code. "))).trim().to_string()
}

/// A few words on what a tool at work is doing, by its title in the terminal.
fn doing(title: &str, lang: &str) -> &'static str {
    let name = title.split('(').next().unwrap_or_default().trim().to_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| name.starts_with(n));
    if is(&["shell", "check", "experiment", "process", "run"]) {
        tr(lang, "выполняю команды", "running commands")
    } else if is(&["update", "write", "create", "edit", "delete"]) {
        tr(lang, "правлю файлы", "changing files")
    } else if is(&["fetch", "web"]) {
        tr(lang, "ищу в интернете", "searching the web")
    } else if is(&["agent", "start"]) {
        tr(lang, "работают помощники", "the helpers are at work")
    } else if name.is_empty() {
        tr(lang, "работаю", "working")
    } else {
        tr(lang, "читаю файлы", "reading files")
    }
}

/// What a call wants to do, as it is asked aloud. (A command is asked about
/// without its flags, «curl example.com»: «прочитай целиком» reads all of it.)
fn wants(title: &str, effect: &str, full: bool, lang: &str) -> String {
    let inner = title.split_once('(').map_or(title, |(_, rest)| rest.strip_suffix(')').unwrap_or(rest));
    match effect {
        "execute" if full => {
            format!("{}{}", tr(lang, "выполнить команду: ", "run the command "), short(inner, 600, lang))
        }
        "execute" => {
            let bare: Vec<&str> = inner.split_whitespace().filter(|w| !w.starts_with('-')).collect();
            format!("{}{}", tr(lang, "выполнить команду: ", "run the command "), short(&bare.join(" "), 100, lang))
        }
        "change" => {
            let file = inner.split([',', ' ']).next().unwrap_or_default();
            format!("{}{}", tr(lang, "изменить файл ", "change the file "), file.rsplit('/').next().unwrap_or(file))
        }
        "plan" => tr(lang, "выполнить этот план", "carry out this plan").to_string(),
        _ => format!("{}{}", tr(lang, "выполнить: ", "run "), short(title, 100, lang)),
    }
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
            self.done = true;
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

    /// Whether `p` (plain), heard while it speaks, is someone speaking over it: a few words, most of them not its
    /// own (what is left of its own voice in the microphone is written down as its own words).
    fn spoken_over(&self, p: &str) -> bool {
        let own = self.echo.as_ref().map_or("", |(said, _)| said.as_str());
        let words: Vec<&str> = p.split(' ').filter(|w| !w.is_empty()).collect();
        let theirs = words.iter().filter(|word| !own.split(' ').any(|its| its == **word)).count();
        words.len() >= 2 && theirs * 2 > words.len()
    }

    /// Its user has been speaking over its voice for a while: it falls silent.
    pub fn interrupted(&mut self, out: &mut dyn Out, now: Instant) {
        if self.speaking {
            out.emit(Heard::Log { kind: "state", text: "spoken over: it falls silent".into() });
            self.hush(out, now);
        }
    }

    /// Whether its own voice sounds now.
    pub fn speaking(&self) -> bool {
        self.speaking
    }

    #[cfg(test)]
    fn dictating(&self) -> bool {
        self.mode == Mode::Dictating
    }

    fn say(&mut self, out: &mut dyn Out, text: &str) {
        self.speaking = true;
        self.echo = Some((plain(text), None));
        out.emit(Heard::Log { kind: "says", text: text.to_string() });
        out.say(text);
    }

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
        // (Said over its own voice, the word comes in one piece with what is left of that voice in the microphone:
        // while it speaks, and just after it was cut short by who spoke over it, the word is the word wherever in
        // the piece it is.)
        let just_now =
            |echo: &(String, Option<Instant>)| echo.1.is_none_or(|ended| now.saturating_duration_since(ended) < ECHO);
        let over = (self.speaking || self.echo.as_ref().is_some_and(just_now))
            && self.mode != Mode::Dictating
            && self.asking.is_none();
        let begins = self.word.begins(text).or_else(|| self.word.after(text).filter(|_| over));
        let rest = begins.map_or("", |at| &text[at..]);
        let command = plain(rest);
        if self.asking.is_some() {
            heard(out);
            return self.answer(out, if command.is_empty() { &p } else { &command }, now);
        }
        // (A pause after the first word, to hear its tone: a short command is one all the same.)
        let short = self.is_short(if begins.is_some() { &command } else { &p });
        if let (Mode::Dictating, Some(dict)) = (self.mode, &mut self.dict) {
            if dict.done {
                return;
            }
            heard(out);
            dict.last = now;
            let ending = if begins.is_some() {
                match self.word.asked(&command) {
                    Some(Ending::Send) => {
                        dict.done = true;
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
        // (As a person is spoken to: who speaks over its voice, or goes on within a while of it, need not call it
        // again. What they say is a request, sent by the word that sends, as any is. Just after its voice only
        // words mostly not its own: what is left of that voice in the microphone is written down too.)
        let follows = match &self.echo {
            _ if self.speaking => self.spoken_over(&p),
            Some((_, Some(ended))) => {
                let since = now.saturating_duration_since(*ended);
                since < FOLLOW && (since >= ECHO || self.spoken_over(&p))
            }
            _ => false,
        };
        // (A run at work is stopped only by who calls it by the word.)
        let follows = follows && !is_one_of(&p, STOP) && !is_one_of(&p, CANCEL);
        let named = begins.is_some();
        let Some(at) = begins.or(follows.then_some(0)) else {
            // (Nothing else is listened to: the room's talk is not even shown.)
            if self.speaking && is_one_of(&p, STOP) {
                heard(out);
                self.hush(out, now);
            }
            return;
        };
        // (Its own voice saying the word, caught by the microphone, calls nobody.)
        if let Some((said, ended)) = &self.echo
            && named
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
        // (Its user's loudness is learnt from what the word began: over its voice they are heard quieter.)
        if named {
            self.own.push(db);
            if self.own.len() > 7 {
                self.own.remove(0);
            }
        }
        let command = if named { command } else { p.clone() };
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
            done: false,
            at: now,
            named,
            last: now,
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
        self.mode = Mode::Idle;
        self.begun = None;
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
            if dict.done {
                self.send(out, now, hear);
            } else if !speaking_now && dict.text.is_empty() && now.duration_since(dict.at) > WORD_ALONE {
                out.play(Sound::Off);
                self.drop_dictation(out, "nothing was said", now);
            } else if !speaking_now && !dict.named && now.saturating_duration_since(dict.last) > FOLLOW {
                // (Begun without the word, and never sent: it was the room's talk.)
                out.play(Sound::Off);
                self.drop_dictation(out, "not sent: dropped", now);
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

    fn send(&mut self, out: &mut dyn Out, now: Instant, hear: &mut dyn FnMut(&[f32]) -> Option<String>) {
        let Some(dict) = self.dict.take() else { return };
        let again = dict.pieces.as_ref().filter(|pieces| pieces.len() > 1).and_then(|pieces| hear(&pieces.concat()));
        // (Heard as one, the word and what sent are taken off again; where they are not found, what was heard first
        // stands.)
        let again = again.and_then(|again| {
            let from = if dict.start_in { self.word.begins(&again)? } else { 0 };
            let to = if dict.end_in {
                self.word.ending(&again).filter(|(_, ending)| *ending == Ending::Send)?.0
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

    fn next_question(&mut self, out: &mut dyn Out, now: Instant) {
        if self.asking.is_none() && !self.waiting.is_empty() {
            let (id, title, effect) = self.waiting.remove(0);
            self.asking = Some(Asking { id, title, effect, times: 0, since: None });
            self.put_question(out, now, false);
        }
    }

    fn decide(&mut self, out: &mut dyn Out, allow: Allow, now: Instant) {
        if let Some(asking) = self.asking.take() {
            out.emit(Heard::Answer { id: asking.id, allow });
        }
        self.next_question(out, now);
    }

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
mod tests {
    use super::*;

    #[derive(Default)]
    struct Seen {
        sounds: Vec<Sound>,
        said: Vec<String>,
        heard: Vec<Heard>,
        hushed: usize,
        typed: Vec<String>,
    }

    impl Out for Seen {
        fn play(&mut self, sound: Sound) {
            self.sounds.push(sound);
        }
        fn say(&mut self, text: &str) {
            self.said.push(text.to_string());
        }
        fn hush(&mut self) {
            self.hushed += 1;
        }
        fn emit(&mut self, heard: Heard) {
            if let Heard::Log { kind: "typing", text } = &heard {
                self.typed.push(text.clone());
            }
            if !matches!(heard, Heard::Log { .. }) {
                self.heard.push(heard);
            }
        }
    }

    fn none(_: &[f32]) -> Option<String> {
        None
    }

    fn talk(lang: &'static str) -> Talk {
        Talk::new(None, lang, Keyword::new(None).0)
    }

    /// Says `text` between the two words.
    fn dictate(talk: &mut Talk, out: &mut Seen, text: &str, at: Instant) {
        talk.piece(out, &format!("Клини, {text}, kleene send."), -20.0, vec![0.0; 16], at);
        talk.tick(out, at, false, &mut none);
    }

    #[test]
    fn a_name_is_heard_as_the_recognition_writes_it() {
        assert_eq!(name("Клод, сделай ревью"), Some((false, "Клод, ".len())));
        assert_eq!(name("Эй, Клода попроси"), Some((false, "Эй, Клода ".len())));
        assert_eq!(name("  Кодекс: запусти тесты"), Some((true, "  Кодекс: ".len())));
        assert_eq!(name("Codex run it").map(|n| n.0), Some(true));
        assert_eq!(name("Cloud, hello").map(|n| n.0), Some(false));
        assert_eq!(name("Clodd"), Some((false, 5)));
        assert_eq!(name("плод, запусти тесты").map(|n| n.0), Some(false));
        assert_eq!(name("плоды"), None);
        assert_eq!(name("Клодиус сказал"), None, "a longer word is another word");
        assert_eq!(name("сделай ревью, Клод"), None, "a name begins a prompt");
        assert_eq!(name("Кодекс2 готов"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn noise_made_into_words_is_not_listened_to() {
        assert!(made_up("Субтитры сделал DimaTorzok"));
        assert!(made_up("Редактор А. Сёмкин, корректор А. Егорова"));
        assert!(made_up("ДИНАМИЧНАЯ МУЗЫКА"));
        assert!(made_up("..."));
        assert!(!made_up("README"));
        assert!(!made_up("открой в редакторе main.rs"));
        assert!(!made_up("Клод, сделай ревью."));
    }

    #[test]
    fn what_is_said_of_an_answer_is_its_say_block_or_its_first_words() {
        assert_eq!(
            said("Fixed `a.rs`.\n\n<say>Починил скидку. Запустить тесты?</say>", "ru"),
            "Починил скидку. Запустить тесты?"
        );
        assert_eq!(said("```rust\nfn a() {}\n```\n\nThe bug was in `a`.\n\nMore.", "ru"), "The bug was in a.");
        assert_eq!(said("```\ncode\n```", "ru"), "Готово.");
        assert_eq!(whole("See:\n```\nx\n```\n<say>Готово.</say>", "ru"), "See:\nЗдесь блок кода.");
        assert_eq!(
            wants("Shell(curl -L --fail https://example.com)", "execute", false, "ru"),
            "выполнить команду: curl https://example.com"
        );
        assert_eq!(wants("Shell(curl -L x)", "execute", true, "ru"), "выполнить команду: curl -L x");
        assert_eq!(wants("Update(src/pricing.py)", "change", false, "ru"), "изменить файл pricing.py");
        assert_eq!(doing("Shell(cargo test)", "ru"), "выполняю команды");
        assert_eq!(doing("Read(a.rs)", "ru"), "читаю файлы");
        assert_eq!(doing("", "ru"), "работаю");
        // (In English the voice's own words are English: the speech says one language.)
        assert_eq!(said("```\ncode\n```", "en"), "Done.");
        for aside in ["<aside/>", " <aside /> ", "<aside></aside>", "<aside>\n</aside>"] {
            assert!(is_aside(aside), "{aside}");
        }
        assert!(!is_aside("<aside>Привет, жду задачи.</aside>"));
        let html = "```html\n<aside>Sidebar</aside>\n```";
        assert_eq!(without_aside(html), html, "HTML in code is the answer's own");
        assert_eq!(without_aside("Use <aside class=\"x\">a</aside> here."), "Use <aside class=\"x\">a</aside> here.");
        assert_eq!(
            said("<aside>Привет — пока нечего делать, ждём задачи.</aside>", "ru"),
            "Привет — пока нечего делать, ждём задачи."
        );
        for refusal in
            ["okay don't execute", "ok, don't", "no", "don't do it", "never", "okay, cancel", "okay stop", "да, отмена"]
        {
            let p = plain(refusal);
            let yes = says_yes(&p) && !p.split(' ').any(|w| NEGATIONS.contains(&w));
            assert!(!yes, "{refusal}");
        }
        assert!(says_no(&plain("Don't.")) && says_yes(&plain("Yes, always")));
        assert_eq!(wants("Update(src/pricing.py)", "change", false, "en"), "change the file pricing.py");
        assert_eq!(doing("Shell(cargo test)", "en"), "running commands");
        assert_eq!(background(1, "en"), "1 agent is at work in the background.");
        assert_eq!(agents_progress(2, 3, "en"), "Agents at work: 2 of 3 done.");
        assert!(spoken("ru").contains("in Russian") && spoken("en").contains("in English"));
        assert!(spoken("ru").contains("never the feminine") && !spoken("en").contains("feminine"));
        assert!(terms("en").any(|w| w == "refactor") && terms("ru").any(|w| w == "закоммить"));
    }

    #[test]
    fn nothing_is_listened_to_before_the_first_word_and_nothing_sent_before_the_last() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        for said in ["запусти тесты", "Стоп", "Отмена", "отправь", "Клини, отправь", "Kleene, don't send", "повтори"]
        {
            talk.piece(&mut out, said, -20.0, vec![0.0; 8], t);
            talk.tick(&mut out, t, false, &mut none);
        }
        assert!(out.heard.is_empty() && out.sounds.is_empty() && out.said.is_empty() && !talk.dictating());
        talk.piece(&mut out, "Клини.", -20.0, vec![0.0; 8], t);
        assert!(talk.dictating() && out.sounds == [Sound::Heard]);
        talk.piece(&mut out, "Запусти тесты", -20.0, vec![0.0; 8], t);
        // (However long one thinks; and "stop" in it is a word like any other.)
        let t = t + Duration::from_secs(600);
        talk.tick(&mut out, t, false, &mut none);
        talk.piece(&mut out, "Стоп.", -20.0, vec![0.0; 8], t);
        talk.piece(&mut out, "и почини, что упало.", -20.0, vec![0.0; 8], t);
        talk.tick(&mut out, t, false, &mut none);
        assert!(out.heard.is_empty() && talk.dictating());
        // (While it records, the word alone or with another command is passed over.)
        for passed in ["Клини.", "Клини, стоп.", "Kleene, повтори", "Клини, новая сессия"]
        {
            talk.piece(&mut out, passed, -20.0, vec![0.0; 8], t);
        }
        talk.tick(&mut out, t, false, &mut none);
        assert!(out.heard.is_empty() && out.said.is_empty() && talk.dictating());
        talk.piece(&mut out, "Клини, отправь.", -20.0, vec![0.0; 8], t);
        talk.tick(&mut out, t, false, &mut none);
        let text = "Запусти тесты Стоп. и почини, что упало.".to_string();
        assert_eq!(out.heard, [Heard::Prompt { agent: "", text }]);
        assert_eq!(out.sounds, [Sound::Heard, Sound::Sent]);
        talk.piece(&mut out, "и ещё кое-что", -20.0, vec![], t);
        talk.tick(&mut out, t + Duration::from_secs(60), false, &mut none);
        assert_eq!(out.heard.len(), 1, "sent: nothing is listened to again");
    }

    #[test]
    fn a_reply_with_two_say_blocks_is_said_once_by_its_last() {
        let answer = "<say>Привет! Всё хорошо, спасибо.</say>\nПривет!\n<say>Всё хорошо. Что будем делать?</say>";
        assert_eq!(said(answer, "ru"), "Всё хорошо. Что будем делать?");
    }

    #[test]
    fn the_words_of_a_request_are_told_as_they_come() {
        let (mut talk, mut out, t) = (talk("en"), Seen::default(), Instant::now());
        talk.piece(&mut out, "Kleene, run the tests", -20.0, vec![0.0; 8], t);
        talk.piece(&mut out, "and the linter", -20.0, vec![0.0; 8], t);
        assert_eq!(out.typed, ["run the tests", "run the tests and the linter"]);
        talk.drop_request(&mut out, t);
        assert!(!talk.dictating() && out.heard.is_empty());
    }

    #[test]
    fn its_user_s_loudness_is_that_of_requests_and_an_aside_teaches_nothing() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.piece(&mut out, "разговор в комнате", -5.0, vec![], t);
        assert!(talk.line().is_infinite(), "the room's talk teaches nothing");
        dictate(&mut talk, &mut out, "запусти тесты", t);
        assert!((talk.line() - -30.0).abs() < 0.01, "its user's own loudness, less ten");
        talk.aside(&mut out);
        assert!(talk.line() == f32::NEG_INFINITY && !talk.dictating());
        dictate(&mut talk, &mut out, "и ещё линтер", t);
        assert_eq!(out.heard.len(), 2, "and the next request is taken");
    }

    #[test]
    fn a_request_in_pieces_is_heard_again_as_one_without_the_two_words() {
        let say = |whole: &'static str| {
            let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
            talk.piece(&mut out, "Клини, Кодекс, запусти", -20.0, vec![0.0; 8], t);
            talk.piece(&mut out, "тест, kleene send", -21.0, vec![0.0; 8], t);
            talk.tick(&mut out, t, false, &mut |all| (all.len() == 16).then(|| whole.to_string()));
            out.heard
        };
        let prompt = |text: &str| [Heard::Prompt { agent: "codex", text: text.into() }];
        assert_eq!(say("Клине, Кодекс, запусти тесты. Клини, отправь."), prompt("запусти тесты."));
        assert_eq!(say("Калинин, кодекс, запусти тесты, kleene send"), prompt("запусти тест"), "the first stands");
        assert_eq!(say("Клини, кодекс, запусти тесты"), prompt("запусти тест"));
    }

    #[test]
    fn a_long_request_keeps_its_words_and_not_its_sound() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.piece(&mut out, "Клини, раз", -20.0, vec![0.0; LONGEST], t);
        talk.piece(&mut out, "два", -20.0, vec![0.0; 8], t);
        assert!(talk.dict.as_ref().unwrap().pieces.is_none());
        talk.piece(&mut out, "kleene send", -20.0, vec![0.0; 8], t);
        talk.tick(&mut out, t, false, &mut |_| panic!("too long to be heard as one"));
        assert_eq!(out.heard, [Heard::Prompt { agent: "", text: "раз два".into() }]);
    }

    #[test]
    fn the_first_word_alone_waits_and_then_rests_and_a_cancel_drops_the_request() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.tick(&mut out, t + Duration::from_secs(20), false, &mut none);
        assert!(talk.dictating());
        talk.tick(&mut out, t + Duration::from_secs(31), true, &mut none);
        assert!(talk.dictating(), "something is being said");
        talk.tick(&mut out, t + Duration::from_secs(31), false, &mut none);
        assert!(!talk.dictating() && out.sounds.last() == Some(&Sound::Off));
        talk.piece(&mut out, "Клини, сделай", -20.0, vec![], t);
        talk.piece(&mut out, "Клини, не отправляй.", -20.0, vec![], t);
        assert!(!talk.dictating() && out.sounds.last() == Some(&Sound::Off));
        // (Said in one breath, the request is dropped all the same.)
        talk.piece(&mut out, "Клини, сделай, kleene don't send", -20.0, vec![], t);
        assert!(!talk.dictating() && out.sounds.last() == Some(&Sound::Off));
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.piece(&mut out, "Клини, отправь", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert!(!talk.dictating() && out.heard.is_empty(), "nothing to send");
    }

    #[test]
    fn start_sends_what_was_said_and_cancel_clears_it_and_ends_the_listening() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        let prompts = |out: &Seen| -> Vec<String> {
            out.heard
                .iter()
                .filter_map(|h| if let Heard::Prompt { text, .. } = h { Some(text.clone()) } else { None })
                .collect()
        };
        // (Said alone after a pause.)
        talk.piece(&mut out, "Клини, поправь футер", -20.0, vec![], t);
        talk.piece(&mut out, "и нажми на кнопку старт", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert!(talk.dictating(), "start inside a sentence is the request's own");
        talk.piece(&mut out, "Старт.", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(prompts(&out), ["поправь футер и нажми на кнопку старт"]);
        assert_eq!(out.sounds.last(), Some(&Sound::Sent));
        // (In one breath, as a sentence of its own.)
        let (mut talk, mut out) = (self::talk("en"), Seen::default());
        talk.piece(&mut out, "Kleene, run the tests. Start.", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(prompts(&out), ["run the tests."]);
        // (Cancel: what was said is forgotten, nothing is sent, and nothing more is listened to.)
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        talk.piece(&mut out, "Клини, удали всё", -20.0, vec![], t);
        talk.piece(&mut out, "Отмена.", -20.0, vec![], t);
        assert!(!talk.dictating() && out.sounds.last() == Some(&Sound::Off));
        talk.piece(&mut out, "Старт", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert!(prompts(&out).is_empty() && !talk.dictating());
        talk.piece(&mut out, "Клини, удали всё. Cancel.", -20.0, vec![], t);
        assert!(!talk.dictating() && prompts(&out).is_empty());
        // (The first word and start with nothing between: there is nothing to send.)
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.piece(&mut out, "Старт", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert!(prompts(&out).is_empty() && !talk.dictating());
    }

    #[test]
    fn the_answer_is_said_and_a_message_meanwhile_goes_to_the_run_at_work() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "Клод, почини скидку", t);
        assert_eq!(out.heard, [Heard::Prompt { agent: "claude", text: "почини скидку".into() }]);
        talk.tool("Shell(cargo test)");
        talk.reply(&mut out, "Plan:\n1. a\n<say>Чиню скидку и запущу тесты.</say>");
        assert_eq!(out.said, ["Чиню скидку и запущу тесты."], "what the work will be, as it begins");
        talk.spoken(&mut out, t);
        talk.reply(&mut out, "Looking at b.py next.");
        talk.reply(&mut out, "<say>Чиню скидку и запущу тесты.</say>");
        assert_eq!(out.said.len(), 1, "nothing for the ears in it, and nothing twice");
        talk.reply(&mut out, "<say>Скидка ни при чём, дело в налоге: чиню его.</say>");
        assert_eq!(out.said.len(), 2, "a turn in the work is said");
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "Клини, как успехи?", -20.0, vec![], t);
        assert_eq!(out.said.last().unwrap(), "Ещё выполняю команды.");
        talk.spoken(&mut out, t);
        talk.progress(Some(agents_progress(5, 9, "ru")));
        talk.piece(&mut out, "Клини, что делаешь", -20.0, vec![], t + Duration::from_secs(9));
        assert!(out.said.last().unwrap().starts_with("Работают агенты: готово 5 из 9."));
        talk.spoken(&mut out, t);
        dictate(&mut talk, &mut out, "и проверь ещё тесты", t + Duration::from_secs(20));
        assert_eq!(out.heard.last(), Some(&Heard::Prompt { agent: "", text: "и проверь ещё тесты".into() }));
        // (Dropped, it leaves the run at work as it was.)
        talk.piece(&mut out, "Клини, и ещё", -20.0, vec![], t + Duration::from_secs(30));
        talk.piece(&mut out, "Клини, не отправляй", -20.0, vec![], t + Duration::from_secs(30));
        talk.result(&mut out, "done", "Changed a.py.\n<say>Починил. Запустить тесты?</say>", t);
        assert_eq!(out.said.last().unwrap(), "Починил. Запустить тесты?", "how the run ends is said");
        assert!(talk.progress.is_none());
        talk.spoken(&mut out, t + Duration::from_secs(40));
        talk.piece(&mut out, "да, запусти", -20.0, vec![], t + Duration::from_secs(50));
        assert!(talk.dictating(), "an answer's question is answered without the first word");
        talk.drop_request(&mut out, t);
        dictate(&mut talk, &mut out, "да", t + Duration::from_secs(50));
        talk.result(&mut out, "stuck", "The check fails.", t);
        assert_eq!(out.said.last().unwrap(), "Не получилось. The check fails.");
    }

    #[test]
    fn a_run_that_ends_while_its_user_dictates_is_kept_and_the_request_is_a_new_one() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "почини скидку", t);
        talk.piece(&mut out, "Клини, а теперь", -20.0, vec![], t);
        talk.ask(&mut out, 1, "Shell(ls)", "execute", t);
        assert!(out.said.is_empty(), "not asked over the words of one who dictates");
        talk.result(&mut out, "done", "<say>Готово, починил.</say>", t);
        assert!(out.said.is_empty() && talk.dictating());
        talk.piece(&mut out, "линтер, kleene send", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(out.heard.last(), Some(&Heard::Prompt { agent: "", text: "а теперь линтер".into() }));
        assert!(out.said.is_empty(), "the run that asked is over");
        talk.result(&mut out, "done", "<say>И линтер.</say>", t);
        assert_eq!(out.said, ["И линтер."]);
    }

    #[test]
    fn a_question_that_came_while_its_user_dictated_is_asked_once_that_is_sent() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "почини скидку", t);
        talk.piece(&mut out, "Клини, и ещё", -20.0, vec![], t);
        talk.ask(&mut out, 7, "Shell(ls)", "execute", t);
        talk.piece(&mut out, "линтер, kleene send", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(out.said, ["Хочу выполнить команду: ls. Разрешить?"]);
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "Клини, да", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 7, allow: Allow::Yes }));
    }

    #[test]
    fn a_command_goes_right_after_the_first_word() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.piece(&mut out, "Клини, повтори", -20.0, vec![], t);
        assert_eq!(out.said, ["Пока нечего повторять."]);
        talk.piece(&mut out, "Стоп", -20.0, vec![], t);
        assert!(!talk.speaking, "it is silenced with no first word");
        talk.piece(&mut out, "Клини, новая сессия", -20.0, vec![], t);
        assert_eq!((out.heard.last(), out.said.len()), (Some(&Heard::Fresh), 2));
        talk.spoken(&mut out, t);
        dictate(&mut talk, &mut out, "сделай ревью", t);
        talk.piece(&mut out, "Отмена", -20.0, vec![], t);
        assert_eq!(out.heard.len(), 2, "said in the room");
        talk.piece(&mut out, "Клини, отмена", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Stop));
        talk.result(&mut out, "cancelled", "", t);
        assert_eq!(out.said.last().unwrap(), "Остановлено.");
        assert!(!talk.dictating());
    }

    #[test]
    fn a_command_after_a_pause_is_one_all_the_same_but_not_inside_a_request() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.piece(&mut out, "Повтори", -20.0, vec![], t);
        assert_eq!(out.said, ["Пока нечего повторять."]);
        assert!(!talk.dictating());
        talk.spoken(&mut out, t);
        dictate(&mut talk, &mut out, "сделай ревью", t);
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.piece(&mut out, "Как успехи?", -20.0, vec![], t);
        assert!(out.said.last().unwrap().starts_with("Ещё работаю.") && !talk.dictating());
        talk.spoken(&mut out, t);
        // (Its answer named the first word: it is not listened to until the sound of that is gone.)
        let t = t + Duration::from_secs(5);
        talk.piece(&mut out, "Клини, проверь и", -20.0, vec![], t);
        talk.piece(&mut out, "повтори", -20.0, vec![], t);
        talk.piece(&mut out, "клини отправь", -20.0, vec![], t);
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(out.heard.last(), Some(&Heard::Prompt { agent: "", text: "проверь и повтори".into() }));
        talk.piece(&mut out, "Клини", -20.0, vec![], t);
        talk.piece(&mut out, "Стоп", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Stop), "the run at work");
    }

    #[test]
    fn a_stop_after_the_first_word_and_a_pause_ends_the_listening() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        for stop in ["Стоп", "Отмена"] {
            talk.piece(&mut out, "Клини", -20.0, vec![], t);
            talk.piece(&mut out, stop, -20.0, vec![], t);
            assert!(!talk.dictating() && out.heard.is_empty() && out.sounds.last() == Some(&Sound::Off), "{stop}");
        }
    }

    #[test]
    fn a_last_word_said_with_a_pause_inside_it_is_one() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        for said in ["Клини, запусти тесты", "и линтер, клини", "отправь"] {
            talk.piece(&mut out, said, -20.0, vec![0.0; 8], t);
        }
        talk.tick(&mut out, t, false, &mut none);
        assert_eq!(out.heard, [Heard::Prompt { agent: "", text: "запусти тесты и линтер".into() }]);
    }

    #[test]
    fn the_first_word_in_its_own_voice_calls_nobody_and_its_user_may_speak_over_it() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "что нового", t);
        talk.result(&mut out, "done", "<say>Вышла новая версия. Kleene готов.</say>", t);
        talk.piece(&mut out, "Клини готов", -24.0, vec![], t);
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "Клини готов", -24.0, vec![], t + Duration::from_secs(1));
        assert!(!talk.dictating());
        dictate(&mut talk, &mut out, "расскажи", t + Duration::from_secs(5));
        talk.result(&mut out, "done", "<say>Исправлены ошибки.</say>", t);
        talk.piece(&mut out, "Клини, хорошо", -20.0, vec![], t);
        assert!(talk.dictating() && !talk.speaking, "it falls silent and listens");
        // (Over its voice the word comes with what is left of that voice before it: it is heard all the same.)
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        dictate(&mut talk, &mut out, "расскажи", t);
        talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
        talk.piece(&mut out, "в расчёте клини, поправь футер", -30.0, vec![], t);
        assert!(talk.dictating() && !talk.speaking);
        assert_eq!(out.typed.last().map(String::as_str), Some("поправь футер"));
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        dictate(&mut talk, &mut out, "расскажи", t);
        talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
        talk.piece(&mut out, "ошибки клини стоп", -30.0, vec![], t);
        assert!(!talk.dictating() && !talk.speaking, "it falls silent");
        // (Spoken over with any words, it falls silent; its own words come back to it and do not hush it.)
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        dictate(&mut talk, &mut out, "расскажи", t);
        talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
        talk.piece(&mut out, "три ошибки в расчёте", -30.0, vec![], t);
        talk.piece(&mut out, "Ошибки", -30.0, vec![], t);
        assert!(talk.speaking, "its own voice, and a word alone");
        talk.piece(&mut out, "подожди, я не про это", -30.0, vec![], t);
        assert!(!talk.speaking && talk.dictating(), "it falls silent, and what they say is a request");
        assert_eq!(out.typed.last().map(String::as_str), Some("подожди, я не про это"));
        let hushed = out.hushed;
        talk.interrupted(&mut out, t);
        assert_eq!(out.hushed, hushed, "silent already");
        talk.piece(&mut out, "Старт", -20.0, vec![], t + Duration::from_secs(2));
        talk.tick(&mut out, t + Duration::from_secs(2), false, &mut none);
        assert!(out.heard.iter().any(|h| matches!(h, Heard::Prompt { text, .. } if text == "подожди, я не про это")));
        // (Within a while of its voice a request needs no first word; never sent, it is dropped.)
        talk.result(&mut out, "done", "<say>Хорошо, слушаю.</say>", t);
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "Хорошо, слушаю", -30.0, vec![], t + Duration::from_secs(1));
        assert!(!talk.dictating(), "its own voice");
        talk.piece(&mut out, "поправь ещё шапку", -20.0, vec![], t + Duration::from_secs(8));
        assert!(talk.dictating());
        talk.tick(&mut out, t + Duration::from_secs(40), false, &mut none);
        assert!(!talk.dictating(), "dropped");
        // (Cut short by who spoke over it, it takes the word from the middle of their piece, as while it spoke.)
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        dictate(&mut talk, &mut out, "расскажи", t);
        talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
        talk.interrupted(&mut out, t);
        talk.piece(&mut out, "скидки клини, поправь футер", -30.0, vec![], t + Duration::from_secs(1));
        assert!(talk.dictating());
        assert_eq!(out.typed.last().map(String::as_str), Some("поправь футер"));
        // (When it is silent, the word inside the room's talk calls nobody.)
        let (mut talk, mut out) = (self::talk("ru"), Seen::default());
        dictate(&mut talk, &mut out, "расскажи", t);
        talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "поправь ещё шапку", -20.0, vec![], t + Duration::from_secs(30));
        assert!(!talk.dictating(), "long after its voice the first word is needed");
        talk.piece(&mut out, "скажи клини чтобы поправил", -20.0, vec![], t + Duration::from_secs(30));
        assert!(!talk.dictating());
    }

    #[test]
    fn a_question_about_progress_is_known_and_the_background_is_told_in_its_number() {
        assert!(asks_how("Расскажи, что ты делаешь?") && asks_how("Как успехи") && !asks_how("Сделай ревью"));
        assert_eq!(background(1, "ru"), "В фоне 1 агент работает.");
        assert!(
            background(3, "ru").contains("3 агента работают") && background(30, "ru").contains("30 агентов работают")
        );
        assert!(background(11, "ru").contains("11 агентов") && background(21, "ru").contains("21 агент работает"));
    }

    #[test]
    fn a_review_s_report_is_told_as_a_person_tells_one_and_layout_is_not_read() {
        let report = "- **bug** `crates/kleene/src/settings.rs:254` — После обновления остаётся старая сумма. Scenario: …\n\
                      - **bug** `crates/kleene/src/main.rs:321` — Команда разрешает правки.\n\
                      • bug crates/kleene/src/main.rs:256 — CLI переносит настройки.\n\nOutcome: done";
        assert_eq!(
            said(report, "ru"),
            "Ревью готово: 3 замечания в 2 файлах. Это settings точка rs, main точка rs. Список на экране; скажи «подробнее», и я прочитаю."
        );
        // (Read whole, it is words: no stars, no quotes of code, a file's name for its path.)
        let read = whole(report, "ru");
        assert!(!read.contains('*') && !read.contains('`') && !read.contains("crates/"), "{read}");
        assert!(read.contains("bug settings.rs — После обновления"), "{read}");
        // (An answer with no findings is its first paragraph, without its marks.)
        assert_eq!(said("## Итог\n\n**Готово**: поправил `a.rs`.", "ru"), "Итог");
        assert_eq!(said("**Готово**: поправил `src/a.rs`.", "ru"), "Готово: поправил a.rs.");
    }

    #[test]
    fn a_server_s_error_is_for_the_screen_and_its_json_is_not_read_aloud() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "сделай ревью", t);
        let error = "the model server reported an error: {\"type\":\"error\",\"status\":400}";
        talk.result(&mut out, "failed", error, t);
        assert_eq!(out.said, ["Не получилось. Сервер модели вернул ошибку. Подробности на экране."]);
        assert_eq!(out.sounds.last(), Some(&Sound::Error));
        // (Words with a bracket in them and no JSON are said as they are.)
        talk.spoken(&mut out, t);
        dictate(&mut talk, &mut out, "ещё раз попробуй", t + Duration::from_secs(5));
        talk.result(&mut out, "stuck", "The check [unit] fails.", t);
        assert_eq!(out.said.last().unwrap(), "Не получилось. The check [unit] fails.");
    }

    #[test]
    fn a_permission_is_asked_aloud_one_at_a_time_and_a_yes_is_a_few_words() {
        let (mut talk, mut out, t) = (talk("ru"), Seen::default(), Instant::now());
        talk.ask(&mut out, 1, "Shell(git push)", "execute", t);
        assert!(out.said.is_empty(), "a run that was typed asks on the screen alone");
        dictate(&mut talk, &mut out, "Кодекс, запушь", t);
        talk.ask(&mut out, 1, "Shell(git push --force origin main)", "execute", t);
        talk.ask(&mut out, 2, "Update(src/a.py)", "change", t);
        assert_eq!(out.said, ["Хочу выполнить команду: git push origin main. Разрешить?"]);
        assert_eq!(out.sounds.last(), Some(&Sound::Ask));
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "давай потом поговорим об этом", -20.0, vec![], t);
        assert_eq!(out.heard.len(), 1, "said to someone else");
        talk.piece(&mut out, "прочитай целиком", -20.0, vec![], t);
        assert_eq!(out.said.last().unwrap(), "Хочу выполнить команду: git push --force origin main. Разрешить?");
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "чего?", -20.0, vec![], t);
        assert_eq!(out.said.last().unwrap(), "Непонятно. Скажи да или нет.");
        talk.piece(&mut out, "Да, всегда.", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 1, allow: Allow::Always }));
        assert_eq!(out.said.last().unwrap(), "Хочу изменить файл a.py. Разрешить?", "the next one");
        talk.piece(&mut out, "нет, не надо", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 2, allow: Allow::No }));

        talk.ask(&mut out, 3, "Shell(rm -rf build)", "execute", t);
        talk.spoken(&mut out, t);
        talk.tick(&mut out, t + Duration::from_secs(61), false, &mut none);
        assert_eq!(out.said.last().unwrap(), "Хочу выполнить команду: rm build. Разрешить?", "asked again, once");
        talk.spoken(&mut out, t + Duration::from_secs(61));
        talk.tick(&mut out, t + Duration::from_secs(122), false, &mut none);
        assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 3, allow: Allow::No }));
        assert_eq!(out.said.last().unwrap(), "Ответа нет, отказываю.");

        talk.ask(&mut out, 4, "Shell(ls)", "execute", t);
        let answers = out.heard.len();
        talk.asked(&mut out, 4, t);
        talk.piece(&mut out, "да", -20.0, vec![], t);
        assert_eq!(out.heard.len(), answers, "answered at the keyboard: the voice's own answer is not sent");
    }

    #[test]
    fn in_english_a_permission_is_asked_in_english_and_a_refusal_with_okay_allows_nothing() {
        let (mut talk, mut out, t) = (talk("en"), Seen::default(), Instant::now());
        dictate(&mut talk, &mut out, "Codex, push it", t);
        for (id, refusal) in [(1, "Okay, don't execute."), (2, "Okay, cancel."), (3, "okay stop it")] {
            talk.ask(&mut out, id, "Shell(git push)", "execute", t);
            assert_eq!(out.said.last().unwrap(), "I want to run the command git push. Allow it?");
            talk.spoken(&mut out, t);
            talk.piece(&mut out, refusal, -20.0, vec![], t);
            let allowed =
                out.heard.iter().any(|h| matches!(h, Heard::Answer { allow: Allow::Yes | Allow::Always, .. }));
            assert!(!allowed, "{refusal}");
            talk.decide(&mut out, Allow::No, t);
        }
        talk.ask(&mut out, 4, "Shell(ls)", "execute", t);
        talk.spoken(&mut out, t);
        talk.piece(&mut out, "Yes, always.", -20.0, vec![], t);
        assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 4, allow: Allow::Always }));
    }
}
