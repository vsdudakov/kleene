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
    Talk::new(None, lang, super::super::keywords::legacy_test_keywords())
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
    assert!(out.said.is_empty());
    talk.piece(&mut out, "Старт.", -20.0, vec![], t);
    talk.tick(&mut out, t, false, &mut none);
    assert_eq!(prompts(&out), ["поправь футер и нажми на кнопку старт"]);
    assert_eq!(out.sounds.last(), Some(&Sound::Sent));
    assert_eq!(out.said, ["Понял, беру в работу."]);
    talk.spoken(&mut out, t);
    talk.piece(&mut out, "Клини, проверь тесты. Старт.", -20.0, vec![], t);
    talk.tick(&mut out, t, false, &mut none);
    assert_eq!(out.said, ["Понял, беру в работу.", "Принял, начинаю."]);
    // (In one breath, as a sentence of its own.)
    let (mut talk, mut out) = (self::talk("en"), Seen::default());
    talk.piece(&mut out, "Kleene, run the tests. Start.", -20.0, vec![], t);
    talk.tick(&mut out, t, false, &mut none);
    assert_eq!(prompts(&out), ["run the tests."]);
    assert_eq!(out.said, ["Got it. I'm on it."]);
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
    assert!(out.said.is_empty());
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
    assert!(!talk.dictating(), "an answer's question is answered between the two words too");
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
    talk.piece(&mut out, "Отмена", -20.0, vec![], t);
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
    assert!(!talk.dictating() && talk.speaking, "while it speaks the first word begins nothing");
    // (Its voice is cut short by "cancel" alone, wherever in the piece; other talk over it is not listened to.)
    let (mut talk, mut out) = (self::talk("ru"), Seen::default());
    dictate(&mut talk, &mut out, "расскажи", t);
    talk.result(&mut out, "done", "<say>Исправлены три ошибки в расчёте скидки.</say>", t);
    talk.piece(&mut out, "подожди, я не про это", -30.0, vec![], t);
    talk.piece(&mut out, "Стоп", -30.0, vec![], t);
    assert!(talk.speaking && !talk.dictating());
    talk.piece(&mut out, "в расчёте отмена", -30.0, vec![], t);
    assert!(!talk.speaking && !talk.dictating(), "it falls silent");
    talk.piece(&mut out, "поправь ещё шапку", -20.0, vec![], t + Duration::from_secs(8));
    assert!(!talk.dictating(), "after its voice the first word is needed as ever");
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
    assert!(background(3, "ru").contains("3 агента работают") && background(30, "ru").contains("30 агентов работают"));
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
    talk.piece(&mut out, "давай потом поговорим", -20.0, vec![], t);
    assert_eq!(out.heard.len(), 1, "and in three words too");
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
        let allowed = out.heard.iter().any(|h| matches!(h, Heard::Answer { allow: Allow::Yes | Allow::Always, .. }));
        assert!(!allowed, "{refusal}");
        talk.decide(&mut out, Allow::No, t);
    }
    talk.ask(&mut out, 4, "Shell(ls)", "execute", t);
    talk.spoken(&mut out, t);
    talk.piece(&mut out, "Yes, always.", -20.0, vec![], t);
    assert_eq!(out.heard.last(), Some(&Heard::Answer { id: 4, allow: Allow::Always }));
}
