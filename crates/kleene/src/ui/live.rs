//! The live area: redrawn in place, while finished output is printed above
//! it into the normal scrollback.
//!
//! Anchored (the default), the live area sits on the terminal's bottom rows
//! from the start, and output fills the screen from the top, scrolling up
//! into the scrollback once it reaches the live area. Inline, the live area
//! follows right after the output.

use crate::term;
use crate::text::Line;
use crossterm::QueueableCommand;
use crossterm::cursor::{MoveTo, MoveToColumn, MoveUp};
use crossterm::style::Print;
use crossterm::terminal::{self, BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use std::io::{self, Write};

pub struct Live {
    /// The row of the live area the cursor is on, counted from its top.
    cursor_row: u16,
    anchor: Option<Anchor>,
}

/// Where things are on screen when the live area is anchored to the bottom.
#[derive(Clone, Copy)]
struct Anchor {
    /// The row the next output line goes on.
    content_row: u16,
    /// The live area's first row.
    live_top: u16,
}

/// What the live area shows: rows no wider than the terminal, and where the cursor goes.
pub struct Frame {
    pub rows: Vec<Line>,
    pub cursor: (u16, u16),
    /// The rows that show the input's text, for a click on it.
    pub input: Vec<InputRow>,
    /// Its rows a click does something on.
    pub targets: Vec<(usize, Target)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The running command: its log opens and closes.
    Log,
    /// An agent of the tray, by its place in the tray's list: it is shown.
    Agent(usize),
}

/// A row of the frame that shows a part of the input's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRow {
    /// The frame's row.
    pub row: usize,
    /// The text's line as it is shown, the column the row begins at, and how many it has.
    pub line: usize,
    pub from: usize,
    pub width: usize,
    /// The line goes on in the next row.
    pub goes_on: bool,
}

impl Live {
    /// Right after the output, as a plain inline prompt.
    pub fn inline() -> Live {
        Live { cursor_row: 0, anchor: None }
    }

    /// On the bottom rows. Clears the visible screen (not the scrollback) and
    /// starts the output at the top.
    pub fn anchored(out: &mut impl Write) -> io::Result<Live> {
        out.queue(Clear(ClearType::All))?.queue(MoveTo(0, 0))?;
        let (_, height) = size();
        Ok(Live { cursor_row: 0, anchor: Some(Anchor { content_row: 0, live_top: height }) })
    }

    /// The terminal's row the live area begins at, where it is known.
    pub fn top(&self) -> Option<u16> {
        self.anchor.map(|a| a.live_top)
    }

    /// Clears the live area, leaving the cursor at its first row.
    pub fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(a) = self.anchor {
            out.queue(MoveTo(0, a.live_top.min(size().1.saturating_sub(1))))?;
        } else {
            out.queue(MoveToColumn(0))?;
            if self.cursor_row > 0 {
                out.queue(MoveUp(self.cursor_row))?;
            }
        }
        out.queue(Clear(ClearType::FromCursorDown))?;
        self.cursor_row = 0;
        Ok(())
    }

    /// The terminal changed size: the live area goes to the new bottom.
    pub fn resized(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(a) = &mut self.anchor {
            let (_, height) = size();
            a.content_row = a.content_row.min(height.saturating_sub(1));
            a.live_top = a.content_row;
            out.queue(MoveTo(0, a.content_row))?.queue(Clear(ClearType::FromCursorDown))?;
        }
        Ok(())
    }

    /// Prints `lines` into the scrollback above the live area, then the frame.
    pub fn print_above(&mut self, out: &mut impl Write, lines: &[Line], frame: &Frame) -> io::Result<()> {
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        if let Some(a) = &mut self.anchor {
            let (width, height) = size();
            out.queue(MoveTo(0, a.content_row))?;
            let rows: usize = lines.iter().map(|l| rows_of(l, width)).sum();
            a.content_row = (usize::from(a.content_row) + rows).min(usize::from(height.saturating_sub(1))) as u16;
        }
        term::write_lines(out, lines, true)?;
        self.draw_rows(out, frame)
    }

    pub fn draw(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        out.queue(BeginSynchronizedUpdate)?;
        self.clear(out)?;
        self.draw_rows(out, frame)
    }

    fn draw_rows(&mut self, out: &mut impl Write, frame: &Frame) -> io::Result<()> {
        let top = self.place(out, frame.rows.len())?;
        for (i, row) in frame.rows.iter().enumerate() {
            if i > 0 {
                out.queue(Print("\r\n"))?;
            }
            term::write_line(out, row, true)?;
        }
        let last = frame.rows.len().saturating_sub(1) as u16;
        let (row, col) = frame.cursor;
        let row = row.min(last);
        if let Some(top) = top {
            out.queue(MoveTo(col, top + row))?;
        } else {
            if last > row {
                out.queue(MoveUp(last - row))?;
            }
            out.queue(MoveToColumn(col))?;
        }
        self.cursor_row = row;
        out.queue(EndSynchronizedUpdate)?;
        out.flush()
    }

    /// Anchored: makes room on the bottom rows for `rows` rows, scrolling the
    /// output up when it would reach them, and moves to their first row.
    fn place(&mut self, out: &mut impl Write, rows: usize) -> io::Result<Option<u16>> {
        let Some(a) = &mut self.anchor else { return Ok(None) };
        let (_, height) = size();
        let rows = u16::try_from(rows).unwrap_or(u16::MAX).min(height);
        let top = height - rows;
        if a.content_row > top {
            out.queue(MoveTo(0, height.saturating_sub(1)))?;
            for _ in 0..a.content_row - top {
                out.queue(Print("\n"))?;
            }
            a.content_row = top;
        }
        a.live_top = top;
        out.queue(MoveTo(0, top))?.queue(Clear(ClearType::FromCursorDown))?;
        Ok(Some(top))
    }
}

fn size() -> (u16, u16) {
    terminal::size().unwrap_or((80, 24))
}

/// How many screen rows a printed line takes at `width` columns.
fn rows_of(line: &Line, width: u16) -> usize {
    line.width().div_ceil(usize::from(width.max(1))).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_takes_the_rows_it_wraps_to() {
        assert_eq!(rows_of(&Line::default(), 80), 1);
        assert_eq!(rows_of(&Line::plain("x".repeat(80)), 80), 1);
        assert_eq!(rows_of(&Line::plain("x".repeat(81)), 80), 2);
        assert_eq!(rows_of(&Line::plain("Привет".repeat(20)), 40), 3);
    }
}
