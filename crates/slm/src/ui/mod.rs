//! The interactive terminal UI, inline in the scrollback: finished output is
//! printed above, the live area at the bottom is redrawn. It drives the
//! core's agents — the main conversation and any started in the background —
//! and draws the events that come back.

mod app;
mod boxes;
mod frame;
mod input;
mod live;
mod mentions;
mod slash;
mod tray;

use crate::text::{Line, style};
use anyhow::Result;
use app::App;
use crossterm::event::{self, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use crossterm::{execute, terminal};
use live::Live;
use slm_core::agents::Agents;
use slm_core::{Config, Shared};
use std::io::{self, Write};

/// `inline` keeps the live area right after the output instead of on the
/// terminal's bottom rows.
/// `resume`: continue a kept conversation at start (`Some(None)`: the most recent).
pub fn run(config: Config, inline: bool, resume: Option<slm_core::Command>) -> Result<()> {
    let header = header(&config, inline);
    let (mode, effort, root) = (config.mode, config.effort, config.root.clone());
    let custom = slm_core::commands::load(&config.command_dirs);
    let shared = Shared::new(&config);
    let agents = Agents::new(config, shared);
    let _terminal = Terminal::enter()?;
    let live = if inline { Live::inline() } else { Live::anchored(&mut io::stdout())? };
    let mut app = App::new(agents, live, mode, effort, root, custom);
    app.print(&header)?;
    if let Some(command) = resume {
        app.send_main(command);
    }
    app.main_loop()
}

/// Raw mode and the terminal's extras for as long as the UI runs.
struct Terminal {
    enhanced: bool,
}

impl Terminal {
    fn enter() -> Result<Terminal> {
        terminal::enable_raw_mode()?;
        let enhanced = terminal::supports_keyboard_enhancement().unwrap_or(false);
        let mut out = io::stdout();
        execute!(out, event::EnableBracketedPaste)?;
        if enhanced {
            execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = terminal::disable_raw_mode();
            previous(info);
        }));
        Ok(Terminal { enhanced })
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let mut out = io::stdout();
        if self.enhanced {
            let _ = execute!(out, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(out, event::DisableBracketedPaste);
        let _ = terminal::disable_raw_mode();
        let _ = writeln!(out);
    }
}

fn header(config: &Config, inline: bool) -> Vec<Line> {
    let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
    let mut lines = if inline || columns < 40 { title_box(config, columns) } else { icon_box(config, columns) };
    lines.extend([
        Line::default(),
        Line::styled("  /help for commands · ? for shortcuts · shift+tab to change mode", style::dim()),
        Line::default(),
    ]);
    if tip_due(&config.root) {
        let at = lines.len() - 1;
        lines.insert(at, Line::styled("  Tip: add .slm/ to .gitignore (memory and run logs live there)", style::dim()));
    }
    lines
}

const TIP_SHOWN: &str = ".slm/gitignore-tip-shown";

/// The `.gitignore` tip is shown once per project, and only where git does
/// not already ignore `.slm/`. Showing it is remembered in `.slm/`.
fn tip_due(root: &std::path::Path) -> bool {
    if root.join(TIP_SHOWN).exists() {
        return false;
    }
    let ignored = std::process::Command::new("git")
        .args(["check-ignore", "-q", ".slm"])
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ignored {
        return false;
    }
    let remembered = std::fs::create_dir_all(root.join(".slm")).and_then(|()| std::fs::write(root.join(TIP_SHOWN), ""));
    remembered.is_ok()
}

/// One line: `✻ slm · model · cwd`.
fn title_box(config: &Config, columns: usize) -> Vec<Line> {
    let start = format!("slm · {} · ", config.endpoint.model);
    let room = columns.saturating_sub(crate::text::width(&start) + 10).max(10);
    let mut line = Line::styled("✻ ", style::fg(style::accent()));
    line.push(format!("{start}{}", short_path(&config.root, room)), style::bold());
    boxes::boxed(vec![line], None, style::fg(style::accent()))
}

/// The icon with the name, the model and endpoint, and the directory beside it.
fn icon_box(config: &Config, columns: usize) -> Vec<Line> {
    let room = columns.saturating_sub(16).max(10);
    let texts = [
        ("slm".to_string(), style::with(style::plain(), crossterm::style::Attribute::Bold)),
        (format!("{} · {}", config.endpoint.model, host_of(&config.endpoint.base_url)), style::dim()),
        (short_path(&config.root, room), style::dim()),
    ];
    let rows = crate::theme::ICON
        .iter()
        .zip(texts)
        .map(|(icon, (text, tone))| {
            let mut row = Line::styled(*icon, style::fg(style::accent()));
            row.push("  ", style::plain());
            row.push(text, tone);
            row.push("  ", style::plain());
            row
        })
        .collect();
    boxes::boxed(rows, None, style::fg(style::accent()))
}

/// `http://127.0.0.1:18000/v1` → `127.0.0.1:18000`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

/// The path with the home directory as `~`, cut from the left to `room` columns.
fn short_path(path: &std::path::Path, room: usize) -> String {
    let text = path.display().to_string();
    let home = std::env::var("HOME").unwrap_or_default();
    let text = match text.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => text,
    };
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= room {
        return text;
    }
    let tail: String = chars[chars.len() - (room - 1)..].iter().collect();
    format!("…{tail}")
}

pub(super) fn help_lines() -> Vec<Line> {
    let mut lines = vec![Line::styled("Commands", style::bold())];
    for c in slash::COMMANDS {
        let mut l = Line::styled(format!("  {:<8}", c.name), style::fg(style::accent_soft()));
        l.push(format!(" {:<24} {}", c.args, c.about), style::dim());
        lines.push(l);
    }
    lines.push(Line::default());
    lines.push(Line::styled("Shortcuts", style::bold()));
    lines.extend(frame::SHORTCUTS.iter().map(|s| Line::styled(format!("  {s}"), style::dim())));
    lines.push(Line::default());
    lines
}
