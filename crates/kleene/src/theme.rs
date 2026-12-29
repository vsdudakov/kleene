//! The palette: every colour the UI uses, in one place. Truecolor where the
//! terminal shows it, else the nearest of the 256.

use crossterm::style::Color;
use std::sync::OnceLock;

/// A colour as 24-bit RGB and as its 256-colour fallback.
#[derive(Clone, Copy)]
pub struct Shade {
    rgb: (u8, u8, u8),
    ansi: u8,
}

impl Shade {
    /// The shade as this terminal shows it: RGB with truecolor, else its ANSI value.
    pub fn color(self) -> Color {
        if TRUECOLOR.get().copied().unwrap_or(true) {
            let (r, g, b) = self.rgb;
            Color::Rgb { r, g, b }
        } else {
            Color::AnsiValue(self.ansi)
        }
    }
}

/// Borders, the header icon, the spinner, the running tool.
pub const ACCENT: Shade = Shade { rgb: (0x2E, 0xC4, 0xB6), ansi: 37 };
/// Inline code, the mode line, highlighted choices.
pub const ACCENT_SOFT: Shade = Shade { rgb: (0x8F, 0xE3, 0xD9), ansi: 116 };
pub const TEXT: Shade = Shade { rgb: (0xE3, 0xEC, 0xEA), ansi: 255 };
/// Secondary text: tool arguments, results, hints.
pub const DIM: Shade = Shade { rgb: (0x7E, 0x8C, 0x8A), ansi: 245 };
pub const SUCCESS: Shade = Shade { rgb: (0x8B, 0xD1, 0x7C), ansi: 114 };
pub const ERROR: Shade = Shade { rgb: (0xEF, 0x6F, 0x6C), ansi: 203 };
pub const WARNING: Shade = Shade { rgb: (0xF2, 0xC1, 0x4E), ansi: 221 };
/// Backgrounds of diff lines and the echoed message.
pub const ADDED_BG: Shade = Shade { rgb: (0x22, 0x4D, 0x2B), ansi: 22 };
pub const REMOVED_BG: Shade = Shade { rgb: (0x5E, 0x26, 0x2A), ansi: 52 };
pub const USER_BG: Shade = Shade { rgb: (0x37, 0x37, 0x37), ansi: 237 };

static TRUECOLOR: OnceLock<bool> = OnceLock::new();

/// Says once, at start, whether the terminal shows 24-bit colour.
pub fn use_truecolor(truecolor: bool) {
    let _ = TRUECOLOR.set(truecolor);
}

/// The header's logo, `(k)*` — the Kleene star on a k — in three rows:
/// each row is its left bracket, the k's part, its right bracket and what
/// stands after it (the star on the first row).
pub const LOGO: [[&str; 4]; 3] = [["⎛", " █ ▄▀ ", "⎞", "✱"], ["⎜", " █▀▄  ", "⎟", " "], ["⎝", " ▀  ▀ ", "⎠", " "]];
