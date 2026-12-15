//! The little words of a Russian sentence carry no stress of their own: they are said with the word after them, as
//! one («на запросы» is «назапро́сы»). The reader of words stresses some of them («нА запросы», «пО таймауту», «А
//! прежняя»), and the voice then struck each as if it were what the sentence is about.

/// The phonemes of a Russian phrase with its prepositions and conjunctions unstressed, where a word follows them.
pub fn at_ease(phonemes: &str) -> String {
    let words: Vec<&str> = phonemes.split(' ').collect();
    let said = words.iter().enumerate().map(|(i, word)| {
        let next = words.get(i + 1).filter(|w| w.starts_with(|c: char| c.is_alphabetic() || c == 'ˈ' || c == 'ˌ'));
        next.and_then(|next| eased(word, next)).unwrap_or(word)
    });
    said.collect::<Vec<_>>().join(" ")
}

/// How a little word is said before `next`.
fn eased(word: &str, next: &str) -> Option<&'static str> {
    // («о» and «а» right before the stressed vowel are [ɐ], further from it [ə].)
    let first = next.chars().find(|c| "ˈaɐəeɛiɪɨoɵuʊʉæɑʌɔ".contains(*c));
    let near = first == Some('ˈ') || !next.contains('ˈ');
    Some(match word {
        "nˈa" | "na" => {
            if near {
                "nɐ"
            } else {
                "nə"
            }
        }
        "pˈo" | "po" => {
            if near {
                "pɐ"
            } else {
                "pə"
            }
        }
        "dˈo" | "do" => {
            if near {
                "dɐ"
            } else {
                "də"
            }
        }
        "zˈa" | "za" => {
            if near {
                "zɐ"
            } else {
                "zə"
            }
        }
        "ˈot" | "ot" => "ɐt",
        "ˈob" | "ob" => "ɐb",
        "ˈo" | "o" | "ˈa" => "ɐ",
        "nˈo" => "no",
        "ˈi" => "i",
        "ˈu" => "u",
        "ˈilʲɪ" => "ɪlʲɪ",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::at_ease;

    #[test]
    fn a_little_word_leans_on_the_one_after_it() {
        assert_eq!(at_ease("ʊxˈodʲɪt nˈa zɐprˈosɨ k bˈazʲe."), "ʊxˈodʲɪt nə zɐprˈosɨ k bˈazʲe.");
        assert_eq!(at_ease("pˈo dˈatʲe, ˈa on"), "pɐ dˈatʲe, ɐ on");
        assert_eq!(at_ease("ʂto nˈa?"), "ʂto nˈa?", "the last word has no other to lean on");
        assert_eq!(at_ease("nˈa, vʲɪzʲmʲˈi"), "nˈa, vʲɪzʲmʲˈi", "nor has one before a comma");
    }
}
