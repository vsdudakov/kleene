//! Whether tests the model wrote catch a mistake: one small change (a
//! mutant) to each function the task names — a comparison or an operator
//! flipped — and the check run against it. A mutant the check still passes
//! is a mistake the tests miss.

/// Operator swaps, tried in order; the first that occurs in a definition's
/// body (after its first line) makes its mutant.
const SWAPS: &[(&str, &str)] = &[
    (" <= ", " < "),
    (" >= ", " > "),
    (" < ", " <= "),
    (" > ", " >= "),
    (" == ", " != "),
    (" === ", " !== "),
    (" != ", " == "),
    (" + ", " - "),
    (" - ", " + "),
    (" * ", " / "),
];

#[derive(Debug, PartialEq, Eq)]
pub struct Mutant {
    /// The file's text with the change.
    pub text: String,
    /// 1-based line of the change.
    pub line: usize,
    pub from: &'static str,
    pub to: &'static str,
}

/// A mutant of the definition spanning `lines` (0-based, half-open) of `text`.
pub fn mutant(text: &str, span: (usize, usize)) -> Option<Mutant> {
    let lines: Vec<&str> = text.lines().collect();
    let body = (span.0 + 1)..span.1.min(lines.len());
    for &(from, to) in SWAPS {
        for i in body.clone() {
            let line = lines[i];
            let code = line.split("//").next().unwrap_or(line).split(" #").next().unwrap_or(line);
            if code.contains(from) && !code.trim_start().starts_with(['#', '*', '/']) {
                let mut changed: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
                changed[i] = line.replacen(from, to, 1);
                let mut text_out = changed.join("\n");
                if text.ends_with('\n') {
                    text_out.push('\n');
                }
                return Some(Mutant { text: text_out, line: i + 1, from: from.trim(), to: to.trim() });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_comparison_in_the_body_is_flipped() {
        let text = "def reorder(level, minimum):\n    # level <= minimum\n    return level <= minimum\n\ndef other():\n    return 1 + 2\n";
        let m = mutant(text, (0, 3)).unwrap();
        assert_eq!((m.line, m.from, m.to), (3, "<=", "<"));
        assert!(m.text.contains("return level < minimum") && m.text.contains("return 1 + 2"));
        assert!(mutant("fn a() {\n    x\n}\n", (0, 3)).is_none());
    }
}
