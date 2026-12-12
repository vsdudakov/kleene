//! Inline language spans (`<en>…</en>`, `<ru>…</ru>`): flattening the tags a text comes
//! with, and running a step outside the spans or span by span (bluetts-text.js).

use super::Lang;
use super::js::{self, Caps, Re, re};

re!(INLINE_LANG_PAIR, r"<(\w+)>([\s\S]*?)<\/\1>", "g");
re!(LANG_TAG_RE, r"<\/?\w+>", "g");
// A tag pair (kept whole) or a stray tag.
re!(SPAN_OR_TAG_RE, r"<([\p{L}\p{N}_]+)>[\s\S]*?<\/\1>|<\/?[\p{L}\p{N}_]+>", "gu");
re!(ANY_NAMED_TAG_RE, r"<\/?([A-Za-z][A-Za-z0-9_-]*)>", "g");
// Python's str.strip() whitespace.
re!(PY_NON_SPACE_RE, r"[^\t\n\v\f\r\x1c-\x1f \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]", "u");
re!(PY_LEAD_RE, r"^[\t\n\v\f\r\x1c-\x1f \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]+", "u");
re!(PY_TRAIL_RE, r"[\t\n\v\f\r\x1c-\x1f \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]+$", "u");

/// `canonicalLang`: a language code in lower case, its aliases resolved.
pub fn canonical_lang(lang: &str) -> String {
    let lower = lang.to_lowercase();
    match lower.as_str() {
        "ge" => "de".to_owned(),
        "en-us" => "en".to_owned(),
        "ru-ru" => "ru".to_owned(),
        _ => lower,
    }
}

/// `modelLang`: the language a tag names, when it is one of this port's two. (The
/// JavaScript knows six; a tag naming one of the other four is here a tag like `<b>`.)
pub fn model_lang(name: &str) -> Option<Lang> {
    match canonical_lang(js::trim(name)).as_str() {
        "ru" => Some(Lang::Ru),
        "en" => Some(Lang::En),
        _ => None,
    }
}

/// `hasInlineLang`
pub fn has_inline_lang(text: &str) -> bool {
    INLINE_LANG_PAIR.test(text)
}

/// Every `<xx>…</xx>` pair of `text`: group 1 the tag's name, group 2 the content.
pub fn inline_pairs(text: &str) -> Vec<Caps<'_>> {
    INLINE_LANG_PAIR.match_all(text)
}

/// `text.replace(LANG_TAG_RE, with)`
pub fn replace_lang_tags(text: &str, with: &str) -> String {
    LANG_TAG_RE.replace_all(text, with)
}

/// Whether `s` has a character that Python's `str.strip()` would keep.
pub fn has_py_non_space(s: &str) -> bool {
    PY_NON_SPACE_RE.test(s)
}

/// Whether `s` begins with white space, as Python's `str.strip()` knows it.
pub fn has_py_lead(s: &str) -> bool {
    PY_LEAD_RE.test(s)
}

/// Whether `s` ends with white space, as Python's `str.strip()` knows it.
pub fn has_py_trail(s: &str) -> bool {
    PY_TRAIL_RE.test(s)
}

/// `pyStrip`: Python's `str.strip()`.
pub fn py_strip(s: &str) -> String {
    PY_TRAIL_RE.replace_first(&PY_LEAD_RE.replace_first(s, ""), "")
}

/// `flatten_tags`: inline tags made flat before anything reads them. A tag that is not a
/// language (`<b>`) is dropped; nested language spans become a flat run of spans, each
/// piece of text inside its innermost language (a closer pops back to its language, a
/// closer for a language not open pops the top); each tag becomes a space; a `<` or `>`
/// that is not part of a tag ("3 < 5") becomes a space.
pub fn flatten_tags(text: &str) -> String {
    let mut stack: Vec<Lang> = Vec::new();
    let mut out = String::new();
    let emit = |piece: &str, stack: &[Lang], out: &mut String| {
        let piece = piece.replace(['<', '>'], " ");
        if piece.is_empty() {
            return;
        }
        match stack.last() {
            Some(top) if has_py_non_space(&piece) => {
                out.push_str(&tagged(top.code(), &piece));
            }
            _ => out.push_str(&piece),
        }
    };
    let mut last = 0;
    for m in ANY_NAMED_TAG_RE.match_all(text) {
        emit(&text[last..m.start()], &stack, &mut out);
        last = m.end();
        let Some(code) = model_lang(m.group(1)) else {
            continue;
        };
        if m.whole().starts_with("</") {
            if let Some(at) = stack.iter().rposition(|&l| l == code) {
                stack.truncate(at);
            } else {
                stack.pop();
            }
        } else {
            stack.push(code);
        }
        out.push(' ');
    }
    emit(&text[last..], &stack, &mut out);
    out
}

/// `_outside_spans`: `f` over the parts of `text` outside `<xx>…</xx>` spans and stray tags.
pub fn outside_spans(text: &str, f: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut last = 0;
    for m in SPAN_OR_TAG_RE.match_all(text) {
        out.push_str(&f(&text[last..m.start()]));
        out.push_str(m.whole());
        last = m.end();
    }
    out.push_str(&f(&text[last..]));
    out
}

/// `_sub_outside` with a function: `re` replaced outside spans.
pub fn sub_outside(re: &Re, text: &str, f: impl Fn(&Caps) -> String) -> String {
    outside_spans(text, |t| re.replace_all_with(t, &f))
}

/// `_sub_outside` with a template.
pub fn sub_outside_str(re: &Re, text: &str, template: &str) -> String {
    outside_spans(text, |t| re.replace_all(t, template))
}

/// `per_span`: `f(piece, lang)` on the text outside inline spans and `f(inner, code)` on
/// each span's content in the span's own language; spans `f` makes inside a span are kept
/// flat (`<en>a </en><en>x at y</en>`).
pub fn per_span(text: &str, lang: Lang, f: impl Fn(&str, Lang) -> String) -> String {
    let mut out = String::new();
    let mut last = 0;
    for m in inline_pairs(text) {
        out.push_str(&f(&text[last..m.start()], lang));
        last = m.end();
        let name = m.group(1);
        let Some(code) = model_lang(name) else {
            out.push_str(m.whole());
            continue;
        };
        let inner = f(m.group(2), code);
        let mut l2 = 0;
        for m2 in inline_pairs(&inner) {
            push_piece(&mut out, name, &inner[l2..m2.start()]);
            out.push_str(m2.whole());
            l2 = m2.end();
        }
        push_piece(&mut out, name, &inner[l2..]);
    }
    out.push_str(&f(&text[last..], lang));
    out
}

/// `<name>content</name>`
pub fn tagged(name: &str, content: &str) -> String {
    format!("<{name}>{content}</{name}>")
}

/// A piece of a span's content, in the span's tag again unless it is blank.
fn push_piece(out: &mut String, name: &str, piece: &str) {
    if has_py_non_space(piece) {
        out.push_str(&tagged(name, piece));
    } else {
        out.push_str(piece);
    }
}
