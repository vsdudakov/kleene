//! `@` mentions: the token being typed, and project paths that match it.

/// The `@` token at the end of the input: where it starts and what follows `@`.
pub fn typed(text: &str) -> Option<(usize, &str)> {
    let start = text.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
    let token = &text[start..];
    token.strip_prefix('@').map(|q| (start, q))
}

/// Paths matching `query`: its characters in order, best first — a
/// substring before a scattered match, then shorter paths.
pub fn fuzzy<'a>(paths: &'a [String], query: &str, most: usize) -> Vec<&'a str> {
    let q = query.to_lowercase();
    let mut scored: Vec<(u8, usize, &str)> = paths
        .iter()
        .filter_map(|p| {
            let lower = p.to_lowercase();
            if lower.contains(&q) {
                Some((0, p.len(), p.as_str()))
            } else if in_order(&lower, &q) {
                Some((1, p.len(), p.as_str()))
            } else {
                None
            }
        })
        .collect();
    scored.sort_unstable();
    scored.into_iter().take(most).map(|(_, _, p)| p).collect()
}

/// Whether the query's characters all occur in the text in that order, with any between.
fn in_order(text: &str, query: &str) -> bool {
    let mut chars = text.chars();
    query.chars().all(|q| chars.any(|c| c == q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_mention_is_the_last_token() {
        assert_eq!(typed("look at @src/ca"), Some((8, "src/ca")));
        assert_eq!(typed("@"), Some((0, "")));
        assert_eq!(typed("mail me@x now"), None);
        assert_eq!(typed("agent"), None);
        assert_eq!(typed("look\u{3000}@src"), Some((7, "src")));
    }

    #[test]
    fn substrings_rank_before_scattered_matches() {
        let paths: Vec<String> = ["src/cart.rs", "crates/kleene/src/cart_view.rs", "src/clock.rs", "README.md"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(fuzzy(&paths, "cart", 5), ["src/cart.rs", "crates/kleene/src/cart_view.rs"]);
        assert_eq!(fuzzy(&paths, "sck", 5), ["src/clock.rs"]);
        assert_eq!(fuzzy(&paths, "", 2).len(), 2);
    }
}
