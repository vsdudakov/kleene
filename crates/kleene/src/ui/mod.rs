//! The interactive terminal UI, on the alternate screen (or inline in the scrollback): finished output is
//! kept above, the live area at the bottom is redrawn. It drives the
//! core's agents — the main conversation and any started in the background —
//! and draws the events that come back.

mod app;
mod boxes;
mod clipboard;
mod core;
mod frame;
mod input;
mod layout;
mod live;
mod mentions;
mod picker;
mod plan;
mod slash;
mod tray;

use crate::text::{Line, style};
use anyhow::Result;
use app::App;
use crossterm::event::{self, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use crossterm::{execute, terminal};
use kleene_core::chat::Setup;
use live::Live;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// `inline` keeps the live area right after the output, in the terminal's scrollback, instead of drawing a
/// screen of its own.
/// `resume`: continue a kept conversation at start.
/// `moved`: what was moved from slm's old folders at this start, said once.
/// `voice`: where the voice keeps what it needs, and whether it starts now.
/// Returns the id of the conversation that was kept, if one was.
pub fn run(
    setup: Setup,
    inline: bool,
    resume: Option<Resume>,
    moved: &[String],
    voice: (crate::voice::Setup, bool),
) -> Result<Option<String>> {
    let tip = tip_due(&setup.root);
    let mut header = header(&setup, inline, tip);
    let at = header.len() - 1;
    for said in moved.iter().rev() {
        header.insert(at, Line::styled(format!("  {said}"), style::dim()));
    }
    let root = setup.root.clone();
    let (model, base_url, key) = (setup.model.clone(), setup.base_url.clone(), setup.api_key.clone());
    let settings_files = setup.settings_files.clone();
    let _terminal = Terminal::enter(!inline)?;
    let live = if inline { Live::inline() } else { Live::screen()? };
    let mut app = App::new(setup, live);
    app.print(&header)?;
    app.header = header;
    if tip {
        // (Only now: a start that failed before the tip was on the screen shows it again.)
        remember_tip(&root);
    }
    app.set_voice(voice.0, &model);
    app.check_connection(model, base_url, key);
    app.layout_switch = crate::settings::layout_switch(&settings_files);
    if !crate::update::turned_off(&settings_files) {
        app.check_update();
    }
    if voice.1 {
        app.set_voice_on(true)?;
    }
    if let Some(resume) = resume {
        let id = match resume {
            Resume::Latest => None,
            Resume::Chosen(id) => Some(id),
        };
        app.send_main(self::core::Command::Resume { id });
    }
    app.main_loop()?;
    let kept = app.kept.take();
    if app.restart {
        // (The updated kleene goes on in this conversation: nothing to say of how to continue it.)
        crate::update::start_again_with(kept.as_deref());
        return Ok(None);
    }
    Ok(kept)
}

pub use picker::Picked;

/// Asks, before anything of the folder is read, whether the person trusts it: a card on the terminal's last rows.
pub fn ask_trust(folder: &Path) -> Result<bool> {
    Ok(ask_before(picker::Trust::new(short_path(folder, 200)))?.unwrap_or(false))
}

/// Asks, at a start where no model was named, which model to work with; `None` when the card was closed.
pub fn choose_model(base_url: &str) -> Result<Option<Picked>> {
    let mut known = app::known("", base_url);
    known.base_url = if base_url == crate::settings::DEFAULT_BASE_URL {
        crate::settings::OPENAI_URL.into()
    } else {
        base_url.into()
    };
    ask_before(picker::ModelPicker::new(known, true))
}

/// Asks with `card` before the UI starts, then takes it off the screen: the answer, or `None` when it was closed.
fn ask_before<A: picker::Ask>(mut card: A) -> Result<Option<A::Answer>> {
    use crossterm::event::{Event as TermEvent, KeyEventKind};
    use picker::Outcome;
    terminal::enable_raw_mode()?;
    let mut out = io::stdout();
    let _ = execute!(out, event::EnableBracketedPaste);
    let mut live = Live::inline();
    let mut asked = || -> Result<Option<A::Answer>> {
        // (Drawn again only when something changed: a key, a paste, a new size, what it waited for.)
        let mut changed = true;
        loop {
            if changed {
                let (width, height) = terminal::size().unwrap_or((80, 24));
                let height = usize::from(height.max(1));
                let (rows, (row, column)) = card.rows(usize::from(width.saturating_sub(1)).max(24), height);
                let first = row.saturating_sub(height / 2).min(rows.len().saturating_sub(height));
                let rows: Vec<Line> = rows.into_iter().skip(first).take(height).collect();
                let cursor = (u16::try_from(row - first).unwrap_or(0), u16::try_from(column).unwrap_or(0));
                live.draw(&mut out, &live::Frame { rows, cursor, input: Vec::new(), targets: Vec::new() })?;
            }
            changed = card.poll();
            if event::poll(std::time::Duration::from_millis(80))? {
                changed = true;
                match event::read()? {
                    TermEvent::Key(key) if key.kind != KeyEventKind::Release => match card.key(key) {
                        Outcome::Stay => {}
                        Outcome::Cancel => return Ok(None),
                        Outcome::Done(answer) => return Ok(Some(answer)),
                    },
                    TermEvent::Paste(text) => card.paste(&text),
                    _ => {}
                }
            }
        }
    };
    let answer = asked();
    let _ = live.clear(&mut out);
    let _ = out.flush();
    let _ = execute!(out, event::DisableBracketedPaste);
    terminal::disable_raw_mode()?;
    answer
}

/// The kept conversation to continue at start.
pub enum Resume {
    /// The most recent (`-c`).
    Latest,
    /// The one picked (`-r`).
    Chosen(String),
}

/// Asks the terminal to tell of clicks, drags and the wheel, or to keep them to itself again: while it tells, a text
/// cannot be selected nor the output scrolled as usual. (Not crossterm's own, which asks for every move of the mouse as
/// well; on Windows there is no other.)
pub(crate) fn clicks(out: &mut impl Write, on: bool) -> io::Result<()> {
    #[cfg(windows)]
    return if on { execute!(out, event::EnableMouseCapture) } else { execute!(out, event::DisableMouseCapture) };
    #[cfg(not(windows))]
    {
        out.write_all(if on { b"\x1b[?1000h\x1b[?1002h\x1b[?1006h" } else { b"\x1b[?1006l\x1b[?1002l\x1b[?1000l" })?;
        out.flush()
    }
}

/// Runs `f` with the terminal as a program outside the UI expects it (no raw mode, no bracketed paste, not on the
/// alternate screen when `screen`): an editor for Ctrl+G, the shell for Ctrl+Z. The UI's terminal is put back after.
pub(crate) fn outside<T>(screen: bool, f: impl FnOnce() -> T) -> T {
    let enhanced = terminal::supports_keyboard_enhancement().unwrap_or(false);
    let mut out = io::stdout();
    if screen {
        let _ = execute!(out, terminal::LeaveAlternateScreen);
    }
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = clicks(&mut out, false);
    let _ = execute!(out, event::DisableBracketedPaste);
    let _ = terminal::disable_raw_mode();
    let result = f();
    let _ = terminal::enable_raw_mode();
    if screen {
        let _ = execute!(out, terminal::EnterAlternateScreen);
    }
    let _ = execute!(out, event::EnableBracketedPaste);
    if enhanced {
        let _ = execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES));
    }
    result
}

/// Raw mode and the terminal's extras for as long as the UI runs.
struct Terminal {
    enhanced: bool,
    /// The UI is on the alternate screen.
    screen: bool,
    /// Set by whichever gives the terminal back first, a panic or the end: it is done once.
    restored: Arc<AtomicBool>,
}

/// The terminal as it was before the UI, unless that was done already.
fn restore(enhanced: bool, screen: bool, restored: &AtomicBool) -> bool {
    if restored.swap(true, Ordering::SeqCst) {
        return false;
    }
    let mut out = io::stdout();
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = clicks(&mut out, false);
    let _ = execute!(out, event::DisableBracketedPaste);
    if screen {
        let _ = execute!(out, terminal::LeaveAlternateScreen);
    }
    let _ = terminal::disable_raw_mode();
    true
}

impl Terminal {
    /// Takes the terminal for the UI: raw mode, bracketed paste, its own screen if asked; the UI's panic gives it back.
    ///
    /// # Errors
    ///
    /// Fails when the terminal refuses a mode.
    fn enter(screen: bool) -> Result<Terminal> {
        terminal::enable_raw_mode()?;
        let enhanced = terminal::supports_keyboard_enhancement().unwrap_or(false);
        let restored = Arc::new(AtomicBool::new(false));
        let guard = Terminal { enhanced, screen, restored: Arc::clone(&restored) };
        let mut out = io::stdout();
        if screen {
            execute!(out, terminal::EnterAlternateScreen)?;
        }
        execute!(out, event::EnableBracketedPaste)?;
        if enhanced {
            execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
        }
        let previous = std::panic::take_hook();
        // (Only the UI's own panic ends the UI: an agent's thread that panics
        // is said as that agent's error, and the UI goes on in the terminal as it has it.)
        let own = std::thread::current().id();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == own {
                restore(enhanced, screen, &restored);
            }
            previous(info);
        }));
        Ok(guard)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore(self.enhanced, self.screen, &self.restored);
        if !self.screen {
            let _ = writeln!(io::stdout());
        }
    }
}

/// `tip`: the `.gitignore` tip is due ([`tip_due`]).
fn header(config: &Setup, inline: bool, tip: bool) -> Vec<Line> {
    let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
    let mut lines = if inline || columns < 40 { title_box(config, columns) } else { icon_box(config, columns) };
    lines.extend([
        Line::default(),
        Line::styled("  Type a task · / commands · ? shortcuts", style::dim()),
        Line::default(),
    ]);
    if tip {
        let at = lines.len() - 1;
        lines.insert(
            at,
            Line::styled(
                "  Tip: add .kleene/* to .gitignore (your conversations, pictures, worktrees), then \
                 !.kleene/skills/ !.kleene/agents/ !.kleene/flows/ to share those",
                style::dim(),
            ),
        );
    }
    lines
}

const TIP_SHOWN: &str = ".kleene/gitignore-tip-shown";

/// The `.gitignore` tip is shown once per project, and only where git says
/// it does not already ignore the kept conversations, `.kleene/sessions/`. Nothing is written here: showing
/// it is remembered by [`remember_tip`] once it is on the screen.
fn tip_due(root: &Path) -> bool {
    tip_due_by("git", root)
}

/// [`tip_due`] with the git program named, for tests.
fn tip_due_by(git: &str, root: &Path) -> bool {
    // (The file itself: a folder of that name, or a link, is not the mark that it was shown.)
    let shown = std::fs::symlink_metadata(root.join(TIP_SHOWN)).is_ok_and(|at| at.is_file());
    !shown && ignored_by(git, root) == Some(false)
}

/// Whether git ignores `.kleene/sessions/` in `root`; `None` where git could not be
/// run at all (it is not installed), which says nothing of the rules.
fn ignored_by(git: &str, root: &Path) -> Option<bool> {
    let status = std::process::Command::new(git)
        .args(["check-ignore", "-q", ".kleene/sessions/"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    Some(status.success())
}

/// The tip was shown. Where this cannot be kept (a directory not to be written to), it is shown again.
fn remember_tip(root: &Path) {
    // (A new file or nothing: a link of the mark's name, as a cloned repository
    // may carry, is not the mark, and writing through it emptied the file it led to
    // at every start.)
    let mark = || std::fs::OpenOptions::new().write(true).create_new(true).open(root.join(TIP_SHOWN));
    let _ = std::fs::create_dir_all(root.join(".kleene")).and_then(|()| mark());
}

/// One line: `(k)* kleene · cwd`, leaving out the directory where the terminal is too narrow for it. (No model:
/// the header stays in the scrollback as it was printed, and a model changed by `/model` is the footer's.)
fn title_box(config: &Setup, columns: usize) -> Vec<Line> {
    let inside = columns.saturating_sub(6);
    let mut rest = String::new();
    let room = inside.saturating_sub(11 + 3);
    if room >= 8 {
        rest.push_str(&format!(" · {}", short_path(&config.root, room)));
    }
    let mut line = Line::styled("(", style::dim());
    line.push("k", style::fg(style::accent()));
    line.push(")", style::dim());
    line.push("*", style::fg(style::accent_soft()));
    line.push(format!(" kleene {}", crate::update::current()), style::bold());
    line.push(rest, style::dim());
    boxes::boxed(vec![line], None, style::fg(style::accent()))
}

/// The logo with the name and the directory beside it. (No model: the header stays in the scrollback as it was
/// printed, and a model changed by `/model` is the footer's.)
fn icon_box(config: &Setup, columns: usize) -> Vec<Line> {
    let project = config.root.file_name().map_or(config.root.as_path(), Path::new);
    let room = columns.saturating_sub(21).clamp(10, 22);
    let texts = [
        (format!("kleene {}", crate::update::current()), style::bold()),
        (short_path(project, room), style::dim()),
        (String::new(), style::dim()),
    ];
    let rows = crate::theme::LOGO
        .iter()
        .zip(texts)
        .map(|([left, k, right, after], (text, tone))| {
            let mut row = Line::styled(*left, style::dim());
            row.push(*k, style::fg(style::accent()));
            row.push(*right, style::dim());
            row.push(*after, style::fg(style::accent_soft()));
            row.push("  ", style::plain());
            row.push(text, tone);
            row.push("  ", style::plain());
            row
        })
        .collect();
    boxes::boxed(rows, None, style::fg(style::accent()))
}

/// The path with the home directory as `~`, cut from the left to `room` columns.
fn short_path(path: &Path, room: usize) -> String {
    let home = kleene_core::home().map(std::path::PathBuf::from);
    shortened(path, home.as_deref(), room)
}

/// [`short_path`] with the home directory given: whole names only, cut by columns.
fn shortened(path: &Path, home: Option<&Path>, room: usize) -> String {
    // (By whole names: `/home/anna-work` is not inside `/home/anna`.)
    let inside = home.filter(|home| !home.as_os_str().is_empty()).and_then(|home| path.strip_prefix(home).ok());
    let text = match inside {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    };
    if crate::text::width(&text) <= room {
        return text;
    }
    // (In columns, the ellipsis being one of them: a wide character takes two.)
    let Some(mut left) = room.checked_sub(1) else { return String::new() };
    let mut from = text.len();
    for (at, c) in text.char_indices().rev() {
        let wide = crate::text::width(c.encode_utf8(&mut [0; 4]));
        if wide > left {
            break;
        }
        left -= wide;
        from = at;
    }
    format!("…{}", &text[from..])
}

/// What `/help` prints: the commands, then the shortcuts.
pub(super) fn help_lines() -> Vec<Line> {
    let mut lines = vec![Line::styled("Commands", style::bold())];
    for c in slash::COMMANDS {
        let mut l = Line::styled(format!("  {:<8}", c.name), style::fg(style::accent_soft()));
        l.push(format!(" {:<24} {}", c.args, c.about), style::dim());
        lines.push(l);
    }
    lines.push(Line::default());
    lines.push(Line::styled("Shortcuts", style::bold()));
    let all = frame::SHORTCUTS.iter().chain(frame::MORE_SHORTCUTS);
    lines.extend(all.map(|s| Line::styled(format!("  {s}"), style::dim())));
    lines.push(Line::default());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_is_given_back_once_whether_a_panic_or_the_end_comes_first() {
        // (Marked as given back already: nothing is written to the test's terminal.)
        let restored = AtomicBool::new(true);
        assert!(!restore(true, false, &restored));
        assert!(!restore(true, false, &restored));
    }

    #[cfg(unix)]
    #[test]
    fn the_gitignore_tip_stays_due_until_it_is_remembered_as_shown() {
        // (`false` stands for a git that says "not ignored", `true` for one that says "ignored".)
        let dir = tempfile::tempdir().unwrap();
        assert!(tip_due_by("false", dir.path()));
        assert!(!dir.path().join(".kleene").exists(), "asking whether it is due writes nothing");
        assert!(tip_due_by("false", dir.path()), "a start that failed before the tip was shown shows it again");
        assert!(!tip_due_by("true", dir.path()));
        remember_tip(dir.path());
        assert!(!tip_due_by("false", dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn the_gitignore_tip_is_shown_again_where_showing_it_could_not_be_remembered() {
        // (A file where the folder would be: the marker cannot be written.)
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".kleene"), "").unwrap();
        remember_tip(dir.path());
        assert!(tip_due_by("false", dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_or_a_link_where_the_mark_would_be_is_not_the_tip_shown() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(TIP_SHOWN)).unwrap();
        assert!(tip_due_by("false", dir.path()), "a folder of the mark's name");
        std::fs::remove_dir(dir.path().join(TIP_SHOWN)).unwrap();
        std::fs::write(dir.path().join("elsewhere"), "").unwrap();
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), dir.path().join(TIP_SHOWN)).unwrap();
        assert!(tip_due_by("false", dir.path()), "a link of the mark's name");
        std::fs::remove_file(dir.path().join(TIP_SHOWN)).unwrap();
        remember_tip(dir.path());
        assert!(!tip_due_by("false", dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn remembering_the_tip_writes_nothing_through_a_link_of_the_mark_s_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".kleene")).unwrap();
        std::fs::write(dir.path().join("README.md"), "kept").unwrap();
        std::os::unix::fs::symlink("../README.md", dir.path().join(TIP_SHOWN)).unwrap();
        remember_tip(dir.path());
        assert_eq!(std::fs::read_to_string(dir.path().join("README.md")).unwrap(), "kept");
        assert!(tip_due_by("false", dir.path()), "the link is still not the mark");
        remember_tip(dir.path());
        assert_eq!(std::fs::read_to_string(dir.path().join("README.md")).unwrap(), "kept");
    }

    #[test]
    fn a_git_that_cannot_be_run_says_nothing_of_the_ignore_rules_and_no_tip_is_due() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(ignored_by("kleene-test-no-such-git", dir.path()), None);
        assert!(!tip_due_by("kleene-test-no-such-git", dir.path()));
        assert!(!dir.path().join(".kleene").exists());
    }

    #[cfg(unix)]
    #[test]
    fn only_a_path_inside_the_home_directory_is_shown_from_the_tilde() {
        let home = Some(Path::new("/home/anna"));
        assert_eq!(shortened(Path::new("/home/anna-work"), home, 40), "/home/anna-work");
        assert_eq!(shortened(Path::new("/home/anna/work"), home, 40), "~/work");
        assert_eq!(shortened(Path::new("/home/anna"), home, 40), "~");
        assert_eq!(shortened(Path::new("/srv/work"), home, 40), "/srv/work");
        assert_eq!(shortened(Path::new("/srv/work"), Some(Path::new("")), 40), "/srv/work");
        assert_eq!(shortened(Path::new("/srv/work"), None, 40), "/srv/work");
    }

    #[cfg(unix)]
    #[test]
    fn a_shortened_path_fits_the_columns_given_with_wide_characters_counted_as_two() {
        let path = Path::new("/srv/一二三四五六七");
        let short = shortened(path, None, 8);
        assert_eq!(short, "…五六七");
        assert!(crate::text::width(&short) <= 8);
        assert_eq!(shortened(Path::new("/srv/project"), None, 8), "…project");
        assert_eq!(shortened(Path::new("/srv/project"), None, 12), "/srv/project");
        assert_eq!(shortened(Path::new("/srv/project"), None, 1), "…");
        assert_eq!(shortened(Path::new("/srv/project"), None, 0), "");
    }
}
