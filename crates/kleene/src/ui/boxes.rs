//! Rounded boxes: every row padded to one width, measured in display columns.

use crate::text::{Line, style};
use crossterm::style::ContentStyle;

/// `content` in a rounded border. With `width`, the box is that wide and rows
/// are cut to fit; without, it is as wide as its widest row. Every line of
/// the result has the same display width.
pub fn boxed(content: Vec<Line>, width: Option<usize>, border: ContentStyle) -> Vec<Line> {
    let inner = match width {
        Some(w) => w.saturating_sub(4),
        None => content.iter().map(Line::width).max().unwrap_or(0),
    };
    let rule = "─".repeat(inner + 2);
    let mut rows = vec![Line::styled(format!("╭{rule}╮"), border)];
    for line in content {
        let line = line.truncated(inner);
        let pad = inner.saturating_sub(line.width());
        let mut row = Line::styled("│ ", border);
        row.spans.extend(line.spans);
        row.push(" ".repeat(pad), style::plain());
        row.push(" │", border);
        rows.push(row);
    }
    rows.push(Line::styled(format!("╰{rule}╯"), border));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_a_box_is_equally_wide() {
        let title = Line::plain("(k)* kleene · inkling-2-mini · ~/Projects/underdy");
        let logo: Vec<Line> = crate::theme::LOGO.iter().map(|row| Line::plain(row.concat())).collect();
        assert!(logo.iter().all(|row| row.width() == 9), "{:?}", logo.iter().map(Line::width).collect::<Vec<_>>());
        let lines = boxed(logo, None, style::plain());
        assert!(lines.iter().all(|l| l.width() == lines[0].width()));
        for width in [None, Some(30), Some(80)] {
            let lines = boxed(vec![title.clone(), Line::plain("Привет, 日本")], width, style::plain());
            let widths: Vec<usize> = lines.iter().map(Line::width).collect();
            assert!(widths.iter().all(|w| *w == widths[0]), "{width:?}: {widths:?}");
            if let Some(w) = width {
                assert_eq!(widths[0], w);
            }
        }
    }
}
