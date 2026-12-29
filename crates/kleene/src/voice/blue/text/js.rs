//! Regular expressions and string helpers with JavaScript semantics, over `regress`.
//!
//! The front end is a port of JavaScript whose behaviour hangs on the details of
//! `String.prototype.replace`, `split`, `matchAll` and `trim`; they are spelled out here
//! once. Offsets are UTF-8 byte offsets; where the JavaScript counted UTF-16 units and it
//! can matter, the caller says so.

use std::ops::Range;

/// A compiled ECMAScript regular expression (the JavaScript source and flags as they are).
pub struct Re {
    re: regress::Regex,
}

/// One match: the whole of it, its groups, and the text it was found in.
pub struct Caps<'t> {
    text: &'t str,
    range: Range<usize>,
    groups: Vec<Option<Range<usize>>>,
}

impl<'t> Caps<'t> {
    /// The matched text (`m[0]`).
    pub fn whole(&self) -> &'t str {
        &self.text[self.range.clone()]
    }

    /// Group `i` (from 1), `None` when it took no part in the match (`undefined`).
    pub fn get(&self, i: usize) -> Option<&'t str> {
        self.groups.get(i - 1).and_then(Clone::clone).map(|r| &self.text[r])
    }

    /// Group `i` (from 1), empty when it took no part in the match.
    pub fn group(&self, i: usize) -> &'t str {
        self.get(i).unwrap_or("")
    }

    /// The match's byte offset in the text (`m.index`).
    pub fn start(&self) -> usize {
        self.range.start
    }

    /// The byte offset just past the match.
    pub fn end(&self) -> usize {
        self.range.end
    }

    /// The text searched (the replacer's last argument).
    pub fn text(&self) -> &'t str {
        self.text
    }

    /// The text before the match.
    pub fn before(&self) -> &'t str {
        &self.text[..self.range.start]
    }

    /// The text after the match.
    pub fn after(&self) -> &'t str {
        &self.text[self.range.end..]
    }

    /// `GetSubstitution`: a replacement template with `$$`, `$&`, `` $` ``, `$'`, `$1`…`$99`.
    fn substitute(&self, template: &str, out: &mut String) {
        let bytes = template.as_bytes();
        let mut i = 0;
        let mut plain = 0;
        while i < bytes.len() {
            if bytes[i] != b'$' || i + 1 >= bytes.len() {
                i += 1;
                continue;
            }
            out.push_str(&template[plain..i]);
            let next = bytes[i + 1];
            let mut used = 2;
            match next {
                b'$' => out.push('$'),
                b'&' => out.push_str(self.whole()),
                b'`' => out.push_str(self.before()),
                b'\'' => out.push_str(self.after()),
                b'0'..=b'9' => {
                    let one = usize::from(next - b'0');
                    let two = bytes.get(i + 2).filter(|b| b.is_ascii_digit()).map(|b| one * 10 + usize::from(b - b'0'));
                    let count = self.groups.len();
                    if let Some(n) = two.filter(|&n| n >= 1 && n <= count) {
                        out.push_str(self.group(n));
                        used = 3;
                    } else if one >= 1 && one <= count {
                        out.push_str(self.group(one));
                    } else {
                        out.push_str(&template[i..i + 2]);
                    }
                }
                _ => {
                    out.push('$');
                    used = 1;
                }
            }
            i += used;
            plain = i;
        }
        out.push_str(&template[plain..]);
    }
}

/// The byte length of the character at `at` (1 at the end of the text).
fn step(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(1, char::len_utf8)
}

impl Re {
    /// Compiles a JavaScript regex; `flags` as JavaScript writes them (`g` and `y` are the
    /// caller's business: which method it calls).
    ///
    /// One difference from JavaScript is known: with `i` and without `u`, regress lets "s"
    /// match U+017F and "k" match U+212A (the Unicode case folding), and JavaScript does not.
    /// A regex with those flags and one of those letters is written with its cases spelled out.
    ///
    /// # Panics
    /// When the source is not a valid regular expression (every source is a constant).
    /// A regular expression that is a person's (their rules of speech): what is wrong with it, if it is not one.
    pub fn parsed(source: &str, flags: &str) -> Result<Re, String> {
        regress::Regex::with_flags(source, flags).map(|re| Re { re }).map_err(|e| format!("{source}: {e}"))
    }

    /// A regular expression of this program's own, a constant: it panics where the source is not one.
    pub fn new(source: &str, flags: &str) -> Re {
        match regress::Regex::with_flags(source, flags) {
            Ok(re) => Re { re },
            Err(e) => panic!("regex {source:?}: {e}"),
        }
    }

    /// The first match at or after byte offset `from` (`exec` with `lastIndex`).
    pub fn find_from<'t>(&self, text: &'t str, from: usize) -> Option<Caps<'t>> {
        let m = self.re.find_from(text, from).next()?;
        Some(Caps { text, range: m.range(), groups: m.captures })
    }

    /// The first match (`text.match(re)` without `g`).
    pub fn find<'t>(&self, text: &'t str) -> Option<Caps<'t>> {
        self.find_from(text, 0)
    }

    /// `re.test(text)` without `g`.
    pub fn test(&self, text: &str) -> bool {
        self.re.find(text).is_some()
    }

    /// A sticky (`y`) test: whether the regex matches starting exactly at `at`.
    pub fn test_at(&self, text: &str, at: usize) -> bool {
        self.re.find_from(text, at).next().is_some_and(|m| m.start() == at)
    }

    /// `[...text.matchAll(re)]` (a `g` regex): after an empty match the search moves one
    /// character on.
    pub fn match_all<'t>(&self, text: &'t str) -> Vec<Caps<'t>> {
        let mut out = Vec::new();
        let mut at = 0;
        while at <= text.len() {
            let Some(m) = self.find_from(text, at) else {
                break;
            };
            at = if m.range.is_empty() { m.end() + step(text, m.end()) } else { m.end() };
            out.push(m);
        }
        out
    }

    /// The number of matches (`(text.match(re) || []).length` with `g`).
    pub fn count(&self, text: &str) -> usize {
        self.match_all(text).len()
    }

    /// `text.replace(re, fn)` with a `g` regex.
    pub fn replace_all_with(&self, text: &str, mut f: impl FnMut(&Caps) -> String) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for m in self.match_all(text) {
            out.push_str(&text[last..m.start()]);
            out.push_str(&f(&m));
            last = m.end();
        }
        out.push_str(&text[last..]);
        out
    }

    /// `text.replace(re, template)` with a `g` regex.
    pub fn replace_all(&self, text: &str, template: &str) -> String {
        self.replace_all_with(text, |m| {
            let mut s = String::new();
            m.substitute(template, &mut s);
            s
        })
    }

    /// `text.replace(re, fn)` without `g`: the first match only.
    pub fn replace_first_with(&self, text: &str, f: impl FnOnce(&Caps) -> String) -> String {
        match self.find(text) {
            None => text.to_owned(),
            Some(m) => format!("{}{}{}", m.before(), f(&m), m.after()),
        }
    }

    /// `text.replace(re, template)` without `g`: the first match only.
    pub fn replace_first(&self, text: &str, template: &str) -> String {
        self.replace_first_with(text, |m| {
            let mut s = String::new();
            m.substitute(template, &mut s);
            s
        })
    }

    /// `text.split(re)`: the pieces between matches with each match's groups after its
    /// piece; a match that is empty at the start of a piece is passed over.
    pub fn split(&self, text: &str) -> Vec<String> {
        if text.is_empty() {
            return if self.test_at(text, 0) { Vec::new() } else { vec![String::new()] };
        }
        let mut out = Vec::new();
        let mut piece = 0;
        let mut at = 0;
        while at < text.len() {
            let Some(m) = self.find_from(text, at) else {
                break;
            };
            // (A match that starts at the end of the text is not tried: q < size.)
            if m.start() >= text.len() {
                break;
            }
            let end = m.end().min(text.len());
            if end == piece {
                at = m.start() + step(text, m.start());
                continue;
            }
            out.push(text[piece..m.start()].to_owned());
            for i in 1..=m.groups.len() {
                out.push(m.group(i).to_owned());
            }
            piece = end;
            at = end;
        }
        out.push(text[piece..].to_owned());
        out
    }
}

/// Declares a regex compiled on first use: `re!(NAME, r"source", "flags")`.
macro_rules! re {
    ($name:ident, $source:expr, $flags:expr) => {
        static $name: std::sync::LazyLock<$crate::voice::blue::text::js::Re> =
            std::sync::LazyLock::new(|| $crate::voice::blue::text::js::Re::new($source, $flags));
    };
}
pub(crate) use re;

/// JavaScript's white space (`\s`, `trim()`): Unicode `Zs`, the line terminators, tab, VT,
/// FF and U+FEFF; not U+0085, which Rust's `trim()` takes.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `s.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.trimEnd()`.
pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_space)
}

re!(SPACES, r"\s+", "g");

/// `s.replace(/\s+/g, ' ')`.
pub fn collapse(s: &str) -> String {
    SPACES.replace_all(s, " ")
}

/// `s.replace(/\s+/g, ' ').trim()`.
pub fn collapse_trim(s: &str) -> String {
    trim(&collapse(s)).to_owned()
}

/// `[...s].join(sep)`: the characters with `sep` between them.
pub fn join_chars(s: &str, sep: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}
