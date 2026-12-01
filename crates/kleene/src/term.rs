//! Writing styled lines to a terminal (ANSI) or to a pipe (plain text).

use crate::text::Line;
use crossterm::QueueableCommand;
use crossterm::style::{Print, PrintStyledContent, StyledContent};
use std::io::{self, Write};

/// Writes `lines`, each ended by `\r\n` (raw mode needs the carriage return).
pub fn write_lines(out: &mut impl Write, lines: &[Line], color: bool) -> io::Result<()> {
    for line in lines {
        write_line(out, line, color)?;
        out.queue(Print("\r\n"))?;
    }
    Ok(())
}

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
