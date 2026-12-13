//! Token budgets: estimating what text costs, and cutting tool results to fit.

/// Roughly what a text costs in tokens: about 3.5 characters a token, which
/// holds for code and over-counts a little for English, so the budget is safe.
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() * 2).div_ceil(7)
}

/// The limits one request and one tool result keep to.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// The model's context for one request: prompt and answer.
    pub context_tokens: usize,
    /// What a request leaves for the answer.
    pub answer_tokens: usize,
    /// The most lines and characters one tool result shows.
    pub result_lines: usize,
    pub result_chars: usize,
    /// The system prompt's share for project instructions.
    pub instructions_chars: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            context_tokens: 120_000,
            answer_tokens: 4_096,
            result_lines: 120,
            result_chars: 8_000,
            instructions_chars: 6_000,
        }
    }
}

impl Budget {
    /// What the prompt of one request may hold.
    pub fn prompt_tokens(&self) -> usize {
        self.context_tokens.saturating_sub(self.answer_tokens)
    }

    /// `text` cut to the result limits, saying what was left out and how to see it.
    pub fn clip(&self, text: &str, narrow_with: &str) -> String {
        clip(text, self.result_lines, self.result_chars, narrow_with)
    }
}

/// The first `max_lines` lines of `text`, at most `max_chars` characters, then
/// `… N more lines, narrow with <how>`.
pub fn clip(text: &str, max_lines: usize, max_chars: usize, narrow_with: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = Vec::new();
    let mut size = 0;
    for line in &lines {
        let cost = line.chars().count() + 1;
        if kept.len() == max_lines || size + cost > max_chars {
            break;
        }
        kept.push(*line);
        size += cost;
    }
    if kept.len() == lines.len() {
        return text.to_string();
    }
    let rest = lines.len() - kept.len();
    if kept.is_empty() {
        let head: String = text.chars().take(max_chars).collect();
        return format!("{head}\n… output cut at {max_chars} characters, narrow with {narrow_with}");
    }
    format!("{}\n… {rest} more lines, narrow with {narrow_with}", kept.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_grow_with_text() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens(&"x".repeat(35)), 10);
    }

    #[test]
    fn clip_keeps_short_text_and_says_what_it_cut() {
        assert_eq!(clip("a\nb", 5, 100, "x"), "a\nb");
        assert_eq!(clip("a\nb\nc\nd", 2, 100, "a range"), "a\nb\n… 2 more lines, narrow with a range");
        assert_eq!(clip("aaaa\nbbbb", 9, 6, "x"), "aaaa\n… 1 more lines, narrow with x");
        assert!(clip(&"z".repeat(50), 9, 10, "x").starts_with("zzzzzzzzzz\n… output cut"));
    }
}
