//! Writing styled lines to a terminal (ANSI) or to a pipe (plain text).

use crate::text::Line;
use crossterm::QueueableCommand;
use crossterm::style::{Print, PrintStyledContent, StyledContent};
use std::io::{self, Write};

/// Writes `lines`, each ended by `\r\n` on a terminal (raw mode needs the
/// carriage return) and by `\n` alone in plain text: `kleene fix > log.txt`
/// left a `\r` at the end of every event's line, and none in the report's.
pub fn write_lines(out: &mut impl Write, lines: &[Line], color: bool) -> io::Result<()> {
    let end = if color { "\r\n" } else { "\n" };
    for line in lines {
        write_line(out, line, color)?;
        out.queue(Print(end))?;
    }
    Ok(())
}

/// Writes one line without its end, styled when `color`.
///
/// # Errors
///
/// When `out` cannot be written.
pub fn write_line(out: &mut impl Write, line: &Line, color: bool) -> io::Result<()> {
    for s in &line.spans {
        if color {
            out.queue(PrintStyledContent(StyledContent::new(s.style, s.text.as_str())))?;
        } else {
            out.queue(Print(s.text.as_str()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_ends_its_lines_without_a_carriage_return_and_a_terminal_s_lines_have_one() {
        let lines = [Line::plain("one"), Line::plain("two")];
        let mut piped = Vec::new();
        write_lines(&mut piped, &lines, false).unwrap();
        assert_eq!(String::from_utf8(piped).unwrap(), "one\ntwo\n");
        let mut shown = Vec::new();
        write_lines(&mut shown, &lines, true).unwrap();
        let shown = String::from_utf8(shown).unwrap();
        assert_eq!(shown.matches("\r\n").count(), 2, "{shown:?}");
        assert!(shown.ends_with("\r\n"), "{shown:?}");
    }
}
