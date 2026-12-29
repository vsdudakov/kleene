//! What a developer's text has and the site's texts did not, written as it is said, before anything else is done to
//! it: names of files and versions (a stop inside one ended the sentence), units of time and size, and in Russian a
//! number in the case and the gender of the word it counts («в 3 файлах» is «в трёх файлах», «2 задачи» is «две
//! задачи»).

use super::js::{Caps, re};
use super::numbers::ru_int;
use super::ru_rules::{count_form, ordinal_genitive};

/// A text as a developer says it; `lang` is "ru" or "en".
pub fn spelled(text: &str, lang: &str) -> String {
    let ru = lang == "ru";
    let text = files(text, if ru { " точка " } else { " dot " });
    if ru { versions(&counted(&dates(&units(&text))), true) } else { versions(&english_units(&text), false) }
}

// `src/app.rs:42` is «app точка R S»: the folders are for the eye.
re!(
    FILE,
    r"(?<![\p{L}\p{N}_@.\/-])(?:\.{0,2}\/)?(?:[\w.-]+\/)*([A-Za-z_][\w-]*(?:\.[\w-]+)*)?\.(rs|pyi?|tsx?|jsx?|mjs|json|toml|ya?ml|md|html?|s?css|sh|txt|lock|sql|swift|kts?|java|go|rb|php|cpp|hpp|png|jpe?g|svg|pdf|csv|log|env|cfg|ini|conf|xml|wav|mp3|mp4|blend|glb|gltf|fbx|obj|stl|usdz?|hdr|exr|psd|tga|webp|zip|apk|gitignore)(?![\p{L}\p{N}_/]|\.\w)(?::\d+)?",
    "gu"
);

/// Names of their own, with a rule of their own.
const NAMES: [&str; 5] = ["Node", "Vue", "Next", "Express", "Three"];

/// File names as they are said: the marks in the name as spaces, `dot` for the dot, the extension spelled.
fn files(text: &str, dot: &str) -> String {
    FILE.replace_all_with(text, |m| {
        if m.group(2) == "js" && NAMES.contains(&m.group(1)) {
            return m.whole().to_owned();
        }
        let name = m.group(1).replace(['_', '-'], " ").replace('.', dot);
        let end = match m.group(2) {
            "rs" => "R S",
            "py" => "P Y",
            "pyi" => "P Y I",
            "ts" => "T S",
            "tsx" => "T S X",
            "js" | "mjs" => "J S",
            "jsx" => "J S X",
            "json" => "JSON",
            "toml" => "TOML",
            "yml" | "yaml" => "YAML",
            "md" => "M D",
            "html" | "htm" => "HTML",
            "css" | "scss" => "CSS",
            "sh" => "S H",
            "txt" => "text",
            "sql" => "SQL",
            "kt" | "kts" => "K T",
            "rb" => "R B",
            "php" => "PHP",
            "cpp" | "hpp" => "C P P",
            "png" => "P N G",
            "svg" => "SVG",
            "pdf" => "PDF",
            "csv" => "CSV",
            "xml" => "XML",
            "cfg" | "conf" => "config",
            "mp3" => "M P 3",
            "mp4" => "M P 4",
            "glb" => "GLB",
            "gltf" => "GLTF",
            "fbx" => "FBX",
            "stl" => "STL",
            "usd" => "USD",
            "usdz" => "USDZ",
            "hdr" => "HDR",
            "exr" => "EXR",
            "psd" => "PSD",
            "tga" => "TGA",
            "webp" => "web P",
            "apk" => "APK",
            "gitignore" => "git ignore",
            other => other,
        };
        if name.is_empty() { format!("{}{end}", dot.trim_start()) } else { format!("{name}{dot}{end}") }
    })
}

// `1.0.7`, `v2.14.0`: never a date (`15.11.2026`, `15.11.26`), never a number with a fraction.
re!(VERSION, r"(?<![\d.,\p{L}])v?(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?:\.(\d{1,3}))?(?!\d|\.\d)", "gu");

re!(NAMED_VERSION, r"(?:верси|релиз|version|release)\p{L}*(?: (?:до|на|с|to|from))? $", "iu");

/// Versions of three or four numbers with a point said between; one that reads as a day is left unless named a
/// version.
fn versions(text: &str, ru: bool) -> String {
    VERSION.replace_all_with(text, |m| {
        // (`1.2.26` is a day, unless it is said to be a version.)
        let number = |n: usize| m.group(n).parse::<u32>().unwrap_or(0);
        let day = m.get(4).is_none()
            && m.group(3).len() == 2
            && (1..=31).contains(&number(1))
            && (1..=12).contains(&number(2));
        if day && !m.whole().starts_with('v') && !NAMED_VERSION.test(m.before()) {
            return m.whole().to_owned();
        }
        let numbers = (1..=4).filter_map(|n| m.get(n));
        if ru {
            // (In words: «до 1…» would put the one in the genitive.)
            numbers.map(|n| ru_int(n.parse().unwrap_or(0), false)).collect::<Vec<_>>().join(" точка ")
        } else {
            numbers.collect::<Vec<_>>().join(" point ")
        }
    })
}

// («с» and «ч» alone are words and initials too often: «в 5 с половиной».)
re!(
    UNIT,
    r"(\d+(?:[.,]\d+)?)[  ]?(мс|сек|мин|[кК]Б|МБ|ГБ|ТБ|ms|KB|MB|GB|TB|px|тыс|мм|см|км|м|°)(\.)?(?![\p{L}\p{N}/])",
    "gu"
);

/// The Russian forms of a unit of the trade; any other is the pixel.
fn unit(written: &str) -> [&'static str; 3] {
    match written {
        "мс" | "ms" => ["миллисекунда", "миллисекунды", "миллисекунд"],
        "сек" => ["секунда", "секунды", "секунд"],
        "мин" => ["минута", "минуты", "минут"],
        "кБ" | "КБ" | "KB" => ["килобайт", "килобайта", "килобайт"],
        "МБ" | "MB" => ["мегабайт", "мегабайта", "мегабайт"],
        "ГБ" | "GB" => ["гигабайт", "гигабайта", "гигабайт"],
        "ТБ" | "TB" => ["терабайт", "терабайта", "терабайт"],
        "тыс" => ["тысяча", "тысячи", "тысяч"],
        "мм" => ["миллиметр", "миллиметра", "миллиметров"],
        "см" => ["сантиметр", "сантиметра", "сантиметров"],
        "км" => ["километр", "километра", "километров"],
        "м" => ["метр", "метра", "метров"],
        "°" => ["градус", "градуса", "градусов"],
        _ => ["пиксель", "пикселя", "пикселей"],
    }
}

// (Past what closes a quotation or code, and what opens the next: «`5 мин.` Потом».)
re!(ENDS, r#"^[`*_»”"')\]]*\s*(?:$|[`*_«“"'(\[]*\p{Lu})"#, "u");

/// Units after a number as Russian words, in the form the number and the word before it ask.
fn units(text: &str) -> String {
    UNIT.replace_all_with(text, |m| {
        // (The stop of «5 мин.» is the sentence's only where the sentence ends.)
        let stop = if m.get(3).is_some() && ENDS.test(m.after()) { "." } else { "" };
        let (number, forms) = (m.group(1), unit(m.group(2)));
        // («до 2 секунд», «вместо 1 секунды», «до 1,5 секунды».)
        let word = match TAKES_GENITIVE.test(m.before()) {
            true if number.contains([',', '.']) || (number.ends_with('1') && !number.ends_with("11")) => forms[1],
            true => forms[2],
            false => count_form(number, forms),
        };
        format!("{number} {word}{stop}")
    })
}

re!(EN_UNIT, r"(\d+(?:[.,]\d+)?) ?(ms|KB|MB|GB|TB|px)(?![\p{L}\p{N}/])", "gu");

/// Units of the trade after a number as English words.
fn english_units(text: &str) -> String {
    EN_UNIT.replace_all_with(text, |m| {
        let word = match m.group(2) {
            "ms" => "millisecond",
            "KB" => "kilobyte",
            "MB" => "megabyte",
            "GB" => "gigabyte",
            "TB" => "terabyte",
            _ => "pixel",
        };
        format!("{} {word}{}", m.group(1), if m.group(1) == "1" { "" } else { "s" })
    })
}

re!(
    DAY,
    r"(?<![\d.,:])(\d{1,2})[  ](января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)(?!\p{L})",
    "gu"
);

/// «5 декабря» is said of when a thing was or will be: «пятого декабря».
fn dates(text: &str) -> String {
    DAY.replace_all_with(text, |m| {
        match m.group(1).parse().ok().filter(|d| (1..=31).contains(d)).and_then(ordinal_genitive) {
            Some(day) => format!("{day} {}", m.group(2)),
            None => m.whole().to_owned(),
        }
    })
}

// A whole number, the adjective there may be between («3 новых файла»), and the word it counts.
re!(
    COUNTED,
    r"(?<![\d.,:№#\p{L}-])(?<!\d[  ])(\d{1,6})([  ])((?:[а-яё]+(?:ых|их|ыми|ими|ым|им|ые|ие|ая|яя|ое|ее|ую|юю|ой|ей)[  ])?)([а-яё]{3,})(?!\p{L})",
    "gu"
);

/// Words that follow a number and are not what it counts.
const OTHERS: [&str; 42] = [
    "точка",
    "или",
    "при",
    "если",
    "после",
    "когда",
    "тоже",
    "также",
    "уже",
    "все",
    "это",
    "эти",
    "они",
    "для",
    "раза",
    "года",
    "меня",
    "тебя",
    "себя",
    "нужно",
    "можно",
    "надо",
    "только",
    "лишь",
    "сразу",
    "была",
    "были",
    "было",
    "прошли",
    "прошла",
    "упали",
    "упала",
    "упало",
    "остались",
    "осталась",
    "осталось",
    "раз",
    "людей",
    "дня",
    "дни",
    "через",
    "между",
];

/// The case a number is to be in, where it is not the one it is written in.
#[derive(Clone, Copy)]
enum Case {
    Dative,
    Instrumental,
    Prepositional,
}

/// A number below a thousand in a case, every word of it declined: 22 is «двадцатью двумя». Not one that ends in one.
fn in_case(n: u64, case: Case) -> Option<String> {
    const SMALL: [&str; 20] = [
        "",
        "",
        "",
        "",
        "",
        "пят",
        "шест",
        "сем",
        "восем",
        "девят",
        "десят",
        "одиннадцат",
        "двенадцат",
        "тринадцат",
        "четырнадцат",
        "пятнадцат",
        "шестнадцат",
        "семнадцат",
        "восемнадцат",
        "девятнадцат",
    ];
    if n == 0 || n >= 1000 {
        return None;
    }
    let small = |k: u64| -> String {
        let few = match case {
            Case::Dative => ["двум", "трём", "четырём"],
            Case::Instrumental => ["двумя", "тремя", "четырьмя"],
            Case::Prepositional => ["двух", "трёх", "четырёх"],
        };
        match k {
            2..=4 => few[k as usize - 2].to_owned(),
            8 if !matches!(case, Case::Instrumental) => "восьми".to_owned(),
            _ if matches!(case, Case::Instrumental) => format!("{}ью", SMALL[k as usize]),
            _ => format!("{}и", SMALL[k as usize]),
        }
    };
    let hundred = match (n / 100, case) {
        (0, _) => None,
        (1, _) => Some("ста".to_owned()),
        (h, Case::Instrumental) => Some(small(h) + "стами"),
        (h, Case::Dative) => Some(small(h) + "стам"),
        (h, Case::Prepositional) => Some(small(h) + "стах"),
    };
    let rest = n % 100;
    let ten = match (rest / 10, case) {
        (0 | 1, _) => None,
        (4, _) => Some("сорока".to_owned()),
        (9, _) => Some("девяноста".to_owned()),
        (2, Case::Instrumental) => Some("двадцатью".to_owned()),
        (3, Case::Instrumental) => Some("тридцатью".to_owned()),
        (2, _) => Some("двадцати".to_owned()),
        (3, _) => Some("тридцати".to_owned()),
        (t, Case::Instrumental) => Some(small(t) + "десятью"),
        (t, _) => Some(small(t) + "десяти"),
    };
    let unit = if rest < 20 { rest } else { rest % 10 };
    if unit == 1 {
        return None;
    }
    let unit = (unit > 0).then(|| small(unit));
    Some([hundred, ten, unit].into_iter().flatten().collect::<Vec<_>>().join(" "))
}

/// How a number is written for the word it counts; `None`: as it is.
fn agreeing(n: u64, between: &str, word: &str) -> Option<String> {
    if OTHERS.contains(&word) {
        return None;
    }
    let ends = |list: &[&str]| list.iter().any(|e| word.ends_with(e));
    let adjective = |list: &[&str]| list.iter().any(|e| between.trim_end().ends_with(e));
    let (tail, teen) = (n % 10, (11..=14).contains(&(n % 100)));
    let one = tail == 1 && !teen;
    if ends(&["ах", "ях"]) {
        return in_case(n, Case::Prepositional);
    }
    if ends(&["ами", "ями"]) {
        return in_case(n, Case::Instrumental);
    }
    // («программ» is no dative.)
    if ends(&["ам", "ям"]) && !word.ends_with("рамм") {
        return in_case(n, Case::Dative);
    }
    // «2 задачи», «22 строки»: a feminine noun after two ends with -ы or -и, a masculine one with -а or -я.
    if tail == 2 && !teen && ends(&["ы", "и"]) {
        return Some(ru_int(n, true));
    }
    if !one {
        return None;
    }
    let alone = between.is_empty();
    let last = |as_one: &str| Some(ru_int(n, false).trim_end_matches("один").to_owned() + as_one);
    if adjective(&["ую", "юю"]) || (alone && ends(&["ку", "чу", "ию", "ту"])) {
        last("одну")
    } else if adjective(&["ая", "яя"]) || (alone && ends(&["ка", "ия", "ча", "ость"])) {
        last("одна")
    } else if adjective(&["ое", "ее"]) || (alone && ends(&["ие", "поле", "место", "слово", "число"]))
    {
        last("одно")
    } else {
        None
    }
}

// What takes the genitive before a number has a rule of its own (`speech.toml`).
re!(
    TAKES_GENITIVE,
    r"(?:^|[^а-яё])(?:до|от|около|более|менее|больше|меньше|свыше|из|без|после|вместо|для|у)[  ]$",
    "iu"
);

/// A number before the word it counts, written to agree with it; left after a word that takes the genitive.
fn counted(text: &str) -> String {
    COUNTED.replace_all_with(text, |m: &Caps| {
        let said = if TAKES_GENITIVE.test(m.before()) {
            None
        } else {
            m.group(1).parse().ok().filter(|&n| n > 0).and_then(|n| agreeing(n, m.group(3), m.group(4)))
        };
        match said {
            Some(number) => format!("{number}{}{}{}", m.group(2), m.group(3), m.group(4)),
            None => m.whole().to_owned(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::spelled;

    #[test]
    fn files_and_versions_are_one_name_with_no_end_of_a_sentence_in_it() {
        for (text, said) in [
            ("Ошибка в app.rs, строка 5.", "Ошибка в app точка R S, строка 5."),
            ("Правлю src/ui/load_user.py:42 сейчас.", "Правлю load user точка P Y сейчас."),
            ("Файл .gitignore не нужен.", "Файл точка git ignore не нужен."),
            ("Обновил CLAUDE.md.", "Обновил CLAUDE точка M D."),
            ("Версия 1.0.7 вышла.", "Версия один точка ноль точка семь вышла."),
            ("Вышла v2.14.0.", "Вышла два точка четырнадцать точка ноль."),
            ("Это Node.js.", "Это Node.js."),
            ("Встреча 15.11.2026.", "Встреча 15.11.2026."),
            ("Встреча 1.2.26.", "Встреча 1.2.26."),
            ("Обновил версию до 1.2.26.", "Обновил версию до один точка два точка двадцать шесть."),
            ("Почта a@b.py есть.", "Почта a@b.py есть."),
            ("Рост 2.5 раза. Всё.", "Рост 2.5 раза. Всё."),
        ] {
            assert_eq!(spelled(text, "ru"), said);
        }
        assert_eq!(spelled("Fixed app.py in 1.2.3.", "en"), "Fixed app dot P Y in 1 point 2 point 3.");
        assert_eq!(spelled("It took 1 ms, then 20 MB.", "en"), "It took 1 millisecond, then 20 megabytes.");
    }

    #[test]
    fn a_number_agrees_with_the_word_it_counts() {
        for (text, said) in [
            ("Ответ за 300 мс.", "Ответ за 300 миллисекунд."),
            ("Вес 1,6 ГБ. Мало.", "Вес 1,6 гигабайта. Мало."),
            ("Жди `5 мин.` Потом тесты.", "Жди `5 минут.` Потом тесты."),
            ("Жди 5 мин. «Потом» тесты.", "Жди 5 минут. «Потом» тесты."),
            ("Сетка 3,5–5 тыс. треугольников, свет 30°.", "Сетка 3,5–5 тысяч треугольников, свет 30 градусов."),
            ("Сохранил house_01.fbx и a.gltf.", "Сохранил house 01 точка FBX и a точка GLTF."),
            ("Ждать 5 мин. или 2 сек.", "Ждать 5 минут или две секунды."),
            ("Правки в 3 файлах.", "Правки в трёх файлах."),
            ("Правки в 12 новых файлах.", "Правки в двенадцати новых файлах."),
            ("Работа с 2 ветками.", "Работа с двумя ветками."),
            ("Работа с 5 файлами.", "Работа с пятью файлами."),
            ("К 4 задачам.", "К четырём задачам."),
            ("Выполнены 1 002 задачи.", "Выполнены 1 002 задачи."),
            ("Осталось 2 задачи.", "Осталось две задачи."),
            ("Есть 22 новые ошибки.", "Есть двадцать две новые ошибки."),
            ("Есть 2 файла и 12 строк.", "Есть 2 файла и 12 строк."),
            ("Нашёл 1 ошибку.", "Нашёл одну ошибку."),
            ("Осталась 21 проверка.", "Осталась двадцать одна проверка."),
            ("Есть 1 замечание.", "Есть одно замечание."),
            ("Упал 1 тест.", "Упал 1 тест."),
            ("Взять 1 или 2.", "Взять 1 или 2."),
            ("До 2 сек.", "До 2 секунд."),
            ("Релиз 5 декабря.", "Релиз пятого декабря."),
        ] {
            assert_eq!(spelled(text, "ru"), said);
        }
    }

    #[test]
    fn every_word_of_a_number_is_in_the_case_of_what_it_counts() {
        for (text, said) in [
            ("Вышло с 22 файлами.", "Вышло с двадцатью двумя файлами."),
            ("Вышло с 8 файлами.", "Вышло с восемью файлами."),
            ("Вышло с 250 файлами.", "Вышло с двумястами пятьюдесятью файлами."),
            ("Вышло с 12 файлами.", "Вышло с двенадцатью файлами."),
            ("К 202 задачам.", "К двумстам двум задачам."),
            ("К 45 задачам.", "К сорока пяти задачам."),
            ("В 88 файлах.", "В восьмидесяти восьми файлах."),
            ("В 340 файлах.", "В трёхстах сорока файлах."),
        ] {
            assert_eq!(spelled(text, "ru"), said);
        }
    }
}
