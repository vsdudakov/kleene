//! What is heard and said in words: the phrases kleene knows, and an answer as it is spoken.

use super::{tr, without_aside};

/// Lowercase words with one space between, no marks, «ё» as «е»: how phrases are compared.
pub fn plain(text: &str) -> String {
    let lower = text.to_lowercase().replace('ё', "е");
    let spaced: String = lower.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `p` is one of the phrases, whole.
pub(super) fn is_one_of(p: &str, phrases: &[&str]) -> bool {
    phrases.contains(&p)
}

/// What stood before the last word, without the comma that parted them.
pub(super) fn without_comma(said: &str) -> &str {
    said.trim_end_matches(|c: char| c.is_whitespace() || c == ',')
}

/// Whether the voice takes `p` (plain) for a command, a yes or a no, so that it cannot be one of its two words.
pub(in crate::voice) fn reserved(p: &str) -> bool {
    [STOP, CANCEL, REPEAT, MORE, NEW].iter().any(|its| is_one_of(p, its)) || says_yes(p) || says_no(p)
}

/// Whether `p` (plain), said while a run is at work, asks how it goes.
pub(super) fn asks_of_work(p: &str) -> bool {
    p.split(' ').count() <= 5 && ASKS_HOW.iter().chain(OF_THE_WORK).any(|asked| p.contains(asked))
}

pub(super) const STOP: &[&str] = &["стоп", "хватит", "тихо", "замолчи", "помолчи", "stop"];
pub(super) const CANCEL: &[&str] = &["отмена", "отмени", "отменить", "отбой", "cancel"];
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
pub(super) const REPEAT: &[&str] =
    &["повтори", "повтори пожалуйста", "еще раз", "повтори еще раз", "repeat", "say it again"];
pub(super) const MORE: &[&str] =
    &["подробнее", "подробней", "расскажи подробнее", "прочитай целиком", "читай целиком", "more", "tell me more"];
pub(super) const NEW: &[&str] =
    &["новая сессия", "новый разговор", "начни заново", "начни сначала", "new session", "start over"];

/// Words that make an answer no yes, as they are after [`plain`] (`don't` is `don t`).
pub(super) const NEGATIONS: &[&str] = &[
    "нет",
    "не",
    "нельзя",
    "стоп",
    "отмена",
    "отмени",
    "подожди",
    "потом",
    "позже",
    "later",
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

/// Whether a plain phrase begins with a yes.
pub(super) fn says_yes(p: &str) -> bool {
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

/// Whether a plain phrase begins with a no.
pub(super) fn says_no(p: &str) -> bool {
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
    // («Плод» and «флот»: «Клод» right after «Клини», as Parakeet was seen to write it.)
    let claude = stem(&["клод", "клоуд", "клауд"], 2)
        || ["клот", "плод", "флот", "claude", "cloud", "claud", "clot", "klod"].contains(&token.as_str())
        || (token.starts_with("clod") && token[3..].chars().all(|c| c == 'd'));
    let codex = stem(&["кодекс", "кодэкс"], 2) || ["кодакс", "codex"].contains(&token.as_str());
    if !claude && !codex {
        return None;
    }
    Some((codex, skip(end, &|c| c.is_whitespace() || ",.!?:;…-".contains(c))))
}

/// At most `most` characters of `text`, cut at a word, with «and so on» where it was cut.
pub(super) fn short(text: &str, most: usize, lang: &str) -> String {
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

/// The `<say>` blocks of an answer, and the answer without them; one never closed stays in the rest.
pub(super) fn say_blocks(answer: &str) -> (Vec<String>, String) {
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
pub(super) fn findings(answer: &str, lang: &str) -> Option<String> {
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
pub(super) fn whole(answer: &str, lang: &str) -> String {
    let answer = &without_aside(answer);
    let (_, rest) = say_blocks(answer);
    unmarked(&without_code(&rest, tr(lang, " Здесь блок кода. ", " Here is a block of code. "))).trim().to_string()
}

/// A few words on what a tool at work is doing, by its title in the terminal.
pub(super) fn doing(title: &str, lang: &str) -> &'static str {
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
pub(super) fn wants(title: &str, effect: &str, full: bool, lang: &str) -> String {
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
