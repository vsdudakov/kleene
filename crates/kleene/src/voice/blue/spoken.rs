//! A text made ready to be said aloud, cut into the sentences a voice says one after another: what is said, not
//! what is shown. Pauses where a dash, a colon, brackets or a line break were (they are breaths in speech, not
//! signs to read), and no quotes, marks or symbols a voice would read aloud. How the words themselves are said
//! (stress, ё, numbers, abbreviations, Latin in Russian) is [`super::text`]'s business.

use regress::Regex;

/// Kept between the digits of 99,6 and 2.8 while commas and stops are put in order.
const HELD: char = '\u{2063}';

fn replace(source: &str, text: &str, to: impl FnMut(&[Option<&str>]) -> String) -> String {
    replace_as("u", source, text, to)
}

fn replace_as(flags: &str, source: &str, text: &str, mut to: impl FnMut(&[Option<&str>]) -> String) -> String {
    let re = Regex::with_flags(source, flags).expect("a rule of speech is a regular expression");
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for m in re.find_iter(text) {
        // (An empty match is the clause before nothing: it says nothing.)
        if m.range().is_empty() {
            continue;
        }
        out.push_str(&text[at..m.range().start]);
        let groups: Vec<Option<&str>> =
            std::iter::once(Some(m.range())).chain(m.groups().skip(1)).map(|g| g.map(|r| &text[r])).collect();
        out.push_str(&to(&groups));
        at = m.range().end;
    }
    out.push_str(&text[at..]);
    out
}

fn words(text: &str) -> usize {
    Regex::with_flags(r"[\p{L}\d]+", "u").expect("a regular expression").find_iter(text).count()
}

/// The text as the sentences a voice says, one after another; `lang` is `ru` or `en`.
pub fn sentences(text: &str, lang: &str) -> Vec<String> {
    let en = lang == "en";
    let all = |g: &[Option<&str>], n: usize| g[n].unwrap_or("").to_string();
    // A quotation, or words left hanging, in the middle of a sentence end nothing: «Вопросы вида "Расскажите о случае,
    // когда..." задают на каждом этапе» is one sentence (cut there, the voice began in its middle).
    let mut clean = replace(r#"[.!?…]+\s*["“”„»](?=\s+[a-zа-яё])|(?:\.{2,}|…)(?=\s+[a-zа-яё])"#, text, |_| ",".into());
    clean = replace(r#"["“”„'`*_#>\\|<{}\[\]«»]"#, &clean, |_| " ".into());
    clean = replace(r"\s*★", &clean, |_| if en { " stars" } else { " звёздочек" }.into());
    clean = clean.replace('→', ", ").replace('×', if en { " by " } else { " на " });
    clean = clean.replace('≈', if en { " about " } else { " примерно " });
    // A list item or a new line: a stop.
    clean = replace(r"^\s*[-•·]\s+", &clean, |_| String::new());
    clean = replace(r"\n+\s*(?:[-•·]\s*)?", &clean, |_| ". ".into());
    // "Action (действия)": the word and what it means, no breath between.
    clean =
        replace(r"([A-Za-z])\s*\(([а-яё]+(?: [а-яё]+)?)\)", &clean, |g| format!("{} {}", all(g, 1), all(g, 2)));
    // A dash and a semicolon are a breath, as a comma is; but not the dash of «в Callbear одно, в Wiserfunding -
    // другое».
    clean = replace(r"(\d)\s[-–—]\s(?=\d)", &clean, |g| all(g, 1) + " ");
    let after = r"([,;]\s+(?:в|во|на|у|для|к|с|о|по|из|от|in|at|for|on|with)\s+[\p{L}\d]+)\s[-–—]\s";
    clean = replace_as("iu", after, &clean, |g| all(g, 1) + " ");
    clean = replace(r"\s[-–—]\s", &clean, |_| ", ".into()).replace(';', ",");
    // A short list after a colon («на каждом этапе: у рекрутера, у менеджера, на финале») stays with what it is of:
    // said alone, its end went up three times in four.
    clean = replace(r":\s+(?=(?:[а-яёa-z0-9-]+ ?){1,3},[^.!?…:]*[.!?…])", &clean, |_| ", ".into());
    // A colon (not 10:30's) after a clause of three words and more ends it as a full stop does: the voice comes
    // down before what is listed. After a word or two («Например: …») it is a breath.
    // (In a question it is a breath too, «Что делать с тестом: починить или удалить?»: one sentence that asks.)
    clean = replace(r"([^.!?…:\n]*):(?!\d)([^.!?…:\n]*\?)?", &clean, |g| {
        let (before, asked) = (all(g, 1), all(g, 2));
        if !asked.is_empty() && super::graphs::asks_by_word(&before) {
            return before + "," + &asked;
        }
        let mark = if words(&before) >= 3 { "." } else { "," };
        before + mark + &asked
    });
    // Brackets: breaths around the aside.
    clean = replace(r"\s*[()]\s*", &clean, |_| ", ".into());
    clean = replace(r"(\d)[,.](\d)", &clean, |g| format!("{}{HELD}{}", all(g, 1), all(g, 2)));
    clean = replace(r"(\s*,\s*)+", &clean, |_| ", ".into());
    clean = replace(r",\s*([.!?])", &clean, |g| all(g, 1));
    clean = replace(r"([.!?])\s*,\s*", &clean, |g| all(g, 1) + " ");
    clean = replace(r"([.!?])(\s*\.)+", &clean, |g| all(g, 1));
    clean = replace(r"\s+", &clean, |_| " ".into());
    // (Not the site's: a quote taken away left its space before the mark, «хорошо .», and the voice
    // said the end as if more were to come.)
    clean = replace(r"\s+([.!?…,])", &clean, |g| all(g, 1));

    let pieces = Regex::with_flags(r"[^.!?…]+[.!?…]+\s*|[^.!?…]+$", "u").expect("a regular expression");
    let said = Regex::with_flags(r"[а-яёa-z0-9]", "iu").expect("a regular expression");
    let list = pieces
        .find_iter(&clean)
        .map(|m| clean[m.range()].trim().trim_start_matches([',', ' ']).to_string())
        .filter(|s| said.find(s).is_some())
        .map(|s| s.replace(HELD, if en { "." } else { "," }));
    // A sentence of a word or two («Да.», "Senior.") goes with the one after it (the last, with the one before):
    // said alone, the voice adds a sound that is no word.
    let (mut out, mut held) = (Vec::<String>::new(), String::new());
    for s in list {
        let short = words(&s) < 3;
        let whole = if held.is_empty() { s } else { format!("{held} {s}") };
        if short {
            held = whole;
        } else {
            out.push(whole);
            held.clear();
        }
    }
    if !held.is_empty() {
        match out.last_mut() {
            Some(last) => {
                last.push(' ');
                last.push_str(&held);
            }
            None => out.push(held),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sentences;

    /// What the site's own `spoken.js` gives for the same texts (but for a space before a mark, taken away here).
    #[test]
    fn a_text_is_cut_as_the_site_cuts_it() {
        for (lang, text, want) in include!("spoken_cases.in") {
            let want: &[&str] = want;
            assert_eq!(sentences(text, lang), want, "{text:?}");
        }
    }
}
