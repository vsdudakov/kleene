//! The live area at the bottom of the terminal: redrawn in place, while
//! finished output is printed above it into the normal scrollback.

use crate::term;
use crate::text::Line;
use crossterm::QueueableCommand;
use crossterm::cursor::{MoveToColumn, MoveUp};
use crossterm::terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use std::io::{self, Write};

#[derive(Default)]
pub struct Live {
    /// The row of the live area the cursor is on, counted from its top.
    cursor_row: u16,
}

/// What the live area shows: rows no wider than the terminal, and where the cursor goes.
pub struct Frame {
    pub rows: Vec<Line>,
    pub cursor: (u16, u16),
}

impl Live {
    /// Clears the live area, leaving the cursor where it started.
    pub fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
        out.queue(MoveToColumn(0))?;
        if self.cursor_row > 0 {
            out.queue(MoveUp(self.cursor_row))?;
        }
        out.queue(Clear(ClearType::FromCursorDown))?;
        self.cursor_row = 0;
        Ok(())
    }

    /// Prints `lines` into the scrollback above the live area, then the frame.
    pub fn print_above(&mut self, out: &mut impl Write, lines: &[Line], frame: &Frame) -> io::Result<()> {
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        term::write_lines(out, lines, true)?;
        self.draw_rows(out, frame)
    }

    pub fn draw(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        self.draw_rows(out, frame)
    }

    fn draw_rows(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        for (i, row) in frame.rows.iter().enumerate() {
            if i > 0 {
                out.queue(crossterm::style::Print("\r\n"))?;
            }
            term::write_line(out, row, true)?;
        }
        let last = frame.rows.len().saturating_sub(1) as u16;
        let (row, col) = frame.cursor;
        let row = row.min(last);
        if last > row {
            out.queue(MoveUp(last - row))?;
        }
        out.queue(MoveToColumn(col))?;
        self.cursor_row = row;
        out.queue(EndSynchronizedUpdate)?;
        out.flush()
    }
}
