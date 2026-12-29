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
    /// Estimated prompt size at which to summarize older messages. Zero disables summaries.
    pub compact_after_tokens: usize,
    /// What a request leaves for the answer.
    pub answer_tokens: usize,
    /// The most lines and characters one tool result shows.
    pub result_lines: usize,
    pub result_chars: usize,
    /// The most characters of one command's output the model is shown: a longer one is kept whole in a file the
    /// result names. None: it is cut as any result is.
    pub shell_chars: Option<usize>,
    /// The most characters of one answer of an MCP server's tool: a longer one is cut, saying so. None: it is cut
    /// as any result is.
    pub mcp_chars: Option<usize>,
    /// The system prompt's share for project instructions.
    pub instructions_chars: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            context_tokens: 120_000,
            compact_after_tokens: 60_000,
            answer_tokens: 4_096,
            result_lines: 120,
            result_chars: 8_000,
            shell_chars: None,
            mcp_chars: None,
            instructions_chars: 6_000,
        }
    }
}

impl Budget {
    /// The limits with a model of a large context, where the person set none: an agent's program (Claude Code, Codex,
    /// Cursor's agent), whose model takes 200,000 tokens and more. (With the usual ones, made for a local model, such
    /// a conversation was summarized at about 45,000 tokens of its model's 200,000, which also began the agent's
    /// program anew; a file took a `read` for every 120 lines.)
    pub fn roomy() -> Budget {
        Budget {
            context_tokens: 200_000,
            compact_after_tokens: 150_000,
            result_lines: 2_000,
            result_chars: 60_000,
            shell_chars: Some(30_000),
            ..Budget::default()
        }
    }

    /// What the prompt of one request may hold.
    pub fn prompt_tokens(&self) -> usize {
        self.context_tokens.saturating_sub(self.answer_tokens)
    }

    /// `text` cut to the result limits, saying what was left out and how to see it.
    pub fn clip(&self, text: &str, narrow_with: &str) -> String {
        clip(text, self.result_lines, self.result_chars, narrow_with)
    }

    /// The result of `tool` as the model is shown it: an MCP server's tool's (`server__tool`) cut to
    /// [`Budget::mcp_chars`]; the shell's as the shell bounded it, its beginning and its end; any other cut to the
    /// result limits.
    pub fn result(&self, tool: &str, text: &str) -> String {
        match self.mcp_chars {
            Some(most) if tool.split_once("__").is_some_and(|(server, _)| !server.is_empty()) => {
                let count = text.chars().count();
                if count <= most {
                    return text.to_string();
                }
                let head: String = text.chars().take(most).collect();
                format!(
                    "{head}\n… the answer cut at {most} of its {count} characters: ask the tool for less (a narrower \
                     query, a page)"
                )
            }
            // (Cut as any result, to its beginning, a command's output lost its end: the failure, and how it exited.)
            _ if tool == "shell" => text.to_string(),
            _ if tool == "read" => self.clip(text, "`start` and `count`"),
            _ => self.clip(text, "a narrower call"),
        }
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

    #[test]
    fn each_tool_s_result_is_cut_to_its_own_bound() {
        let long = (1..=300).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let usual = Budget::default();
        let clipped = usual.clip(&long, "a narrower call");
        for tool in ["grep", "tracker__search"] {
            assert_eq!(usual.result(tool, &long), clipped, "unset: {tool} as before");
        }
        assert!(usual.result("read", &long).ends_with("… 180 more lines, narrow with `start` and `count`"));
        assert_eq!(usual.result("shell", &long), long, "the shell bounds its own output");
        let bounded = Budget { shell_chars: Some(50), mcp_chars: Some(100), ..Budget::default() };
        assert_eq!(bounded.result("grep", &long), clipped);
        assert_eq!(bounded.result("shell", &long), long, "the shell bounds its own output");
        let cut = bounded.result("tracker__search", &long);
        assert!(cut.starts_with(&long[..100]), "{cut}");
        assert!(
            cut.ends_with(&format!(
                "cut at 100 of its {} characters: ask the tool for less (a narrower query, a page)",
                long.len()
            )),
            "{cut}"
        );
        assert_eq!(bounded.result("tracker__search", "short"), "short");
        assert_eq!(bounded.result("__x", &long), clipped, "not a server's tool");
    }
}
