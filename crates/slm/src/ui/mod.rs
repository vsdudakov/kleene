//! The interactive terminal UI, inline in the scrollback: finished output is
//! printed above, the live area at the bottom is redrawn. It sends commands
//! to the session's thread and draws the events that come back.

mod boxes;
mod frame;
mod input;
mod live;
mod slash;

use crate::render::{self, Options};
use crate::text::{Line, style};
use anyhow::Result;
use crossterm::event::{
    self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::{execute, terminal};
use frame::{Busy, Permission};
use input::Editor;
use live::Live;
use slash::Parsed;
use slm_core::events::{Answer, Command, Event, Phase};
use slm_core::model::Effort;
use slm_core::session::CHAT;
use slm_core::{Config, Handle, Mode, Session, spawn};
use std::collections::VecDeque;
use std::io::{self, Stdout, Write};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(80);
const FLASH_FOR: Duration = Duration::from_secs(2);

/// `inline` keeps the live area right after the output instead of on the
/// terminal's bottom rows.
pub fn run(config: Config, inline: bool) -> Result<()> {
    let header = header(&config, inline);
    let (mode, effort) = (config.mode, config.effort);
    let handle = spawn(Session::new(config, Vec::new()));
    let _terminal = Terminal::enter()?;
    let live = if inline { Live::inline() } else { Live::anchored(&mut io::stdout())? };
    let mut app = App::new(handle, live, mode, effort);
    app.print(&header)?;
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

struct App {
    handle: Handle,
    out: Stdout,
    live: Live,
    editor: Editor,
    busy: Option<Busy>,
    permission: Option<Permission>,
    person: Option<(u64, String)>,
    mode: Mode,
    effort: Effort,
    reasoning: bool,
    help: bool,
    popup: usize,
    flash: Option<(String, Instant)>,
    exit_armed: Option<Instant>,
    queued: VecDeque<String>,
    tick: usize,
    quit: bool,
}

impl App {
    fn new(handle: Handle, live: Live, mode: Mode, effort: Effort) -> App {
        App {
            handle,
            out: io::stdout(),
            live,
            editor: Editor::default(),
            busy: None,
            permission: None,
            person: None,
            mode,
            effort,
            reasoning: false,
            help: false,
            popup: 0,
            flash: None,
            exit_armed: None,
            queued: VecDeque::new(),
            tick: 0,
            quit: false,
        }
    }

    fn main_loop(&mut self) -> Result<()> {
        self.draw()?;
        while !self.quit {
            let mut changed = false;
            while let Ok(e) = self.handle.events.try_recv() {
                self.on_core(&e)?;
                changed = true;
            }
            if event::poll(TICK)? {
                changed = true;
                match event::read()? {
                    TermEvent::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key)?,
                    TermEvent::Paste(text) => self.editor.insert(&text),
                    TermEvent::Resize(..) => self.live.resized(&mut self.out)?,
                    _ => {}
                }
            }
            self.tick += 1;
            if self.flash.as_ref().is_some_and(|(_, at)| at.elapsed() > FLASH_FOR) {
                self.flash = None;
                changed = true;
            }
            if changed || self.busy.is_some() {
                self.draw()?;
            }
        }
        if self.busy.is_some() {
            self.handle.cancel();
        }
        self.live.clear(&mut self.out)?;
        self.out.flush()?;
        Ok(())
    }

    fn view(&self) -> frame::View<'_> {
        frame::View {
            width: terminal::size().map_or(80, |(w, _)| w),
            tick: self.tick,
            editor: &self.editor,
            busy: self.busy.as_ref(),
            permission: self.permission.as_ref(),
            person: self.person.as_ref().map(|(_, q)| q.as_str()),
            mode: self.mode,
            effort: self.effort,
            help: self.help,
            popup: self.popup,
            flash: self.flash.as_ref().map(|(f, _)| f.as_str()),
        }
    }

    fn draw(&mut self) -> Result<()> {
        let f = frame::frame(&self.view());
        self.live.draw(&mut self.out, &f)?;
        Ok(())
    }

    fn print(&mut self, lines: &[Line]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let columns = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let lines = &render::wrap(lines, columns);
        let f = frame::frame(&self.view());
        self.live.print_above(&mut self.out, lines, &f)?;
        Ok(())
    }

    fn say(&mut self, text: &str) -> Result<()> {
        self.print(&[Line::styled(format!("  ⎿  {text}"), style::dim()), Line::default()])
    }

    fn flash(&mut self, text: &str) {
        self.flash = Some((text.to_string(), Instant::now()));
    }

    fn on_core(&mut self, e: &Event) -> Result<()> {
        self.track(e)?;
        let lines = render::event(e, Options { reasoning: self.reasoning, interactive: true });
        self.print(&lines)?;
        if self.busy.is_none()
            && let Some(next) = self.queued.pop_front()
        {
            self.submit(&next)?;
        }
        Ok(())
    }

    /// Keeps the live area's state in step with the run.
    fn track(&mut self, e: &Event) -> Result<()> {
        match e {
            Event::ModelStarted { .. } => {
                if let Some(b) = &mut self.busy {
                    b.earlier_tokens += b.tokens;
                    b.tokens = 0;
                    b.phase = Phase::Thinking;
                }
            }
            Event::ModelProgress { phase, tokens } => {
                if let Some(b) = &mut self.busy {
                    b.phase = *phase;
                    b.tokens = *tokens;
                }
            }
            Event::ToolStarted { title } => {
                if let Some(b) = &mut self.busy {
                    b.tool = Some(title.clone());
                }
            }
            Event::ToolFinished { .. } => {
                if let Some(b) = &mut self.busy {
                    b.tool = None;
                }
            }
            Event::PermissionAsked { id, title, question, effect, preview } => {
                if let Some(b) = &mut self.busy {
                    b.wait();
                }
                self.permission = Some(Permission {
                    id: *id,
                    title: title.clone(),
                    question: question.clone(),
                    effect: *effect,
                    preview: preview.clone(),
                    selected: 0,
                });
            }
            Event::PersonAsked { id, question } => {
                if let Some(b) = &mut self.busy {
                    b.wait();
                }
                self.person = Some((*id, question.clone()));
            }
            Event::RunFinished { .. } => self.busy = None,
            Event::Settings { mode, effort, model } => {
                let changed = *effort != self.effort;
                self.mode = *mode;
                self.effort = *effort;
                if changed {
                    self.say(&format!("Effort {effort} · model {model}"))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_key(&mut self, key: KeyEvent) -> Result<()> {
        if self.permission.is_some() {
            self.on_permission_key(key);
            return Ok(());
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if !(ctrl && key.code == KeyCode::Char('c')) {
            self.exit_armed = None;
        }
        match key.code {
            KeyCode::Char('c') if ctrl => self.on_ctrl_c(),
            KeyCode::Char('d') if ctrl && self.editor.is_empty() => self.quit = true,
            KeyCode::Char('r') if ctrl => {
                self.reasoning = !self.reasoning;
                let state = if self.reasoning { "in full" } else { "collapsed" };
                self.flash(&format!("Reasoning {state} from the next answer"));
            }
            KeyCode::Char('u') if ctrl => self.editor.delete_to_start(),
            KeyCode::Char('w') if ctrl => self.editor.delete_word(),
            KeyCode::Char('a') if ctrl => self.editor.home(),
            KeyCode::Char('e') if ctrl => self.editor.end(),
            KeyCode::Char('j') if ctrl => self.editor.insert("\n"),
            KeyCode::Char('?') if self.editor.is_empty() => self.help = !self.help,
            KeyCode::Char(c) => {
                self.help = false;
                self.popup = 0;
                self.editor.insert(c.encode_utf8(&mut [0; 4]));
            }
            KeyCode::Enter if key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => {
                self.editor.insert("\n");
            }
            KeyCode::Enter => self.on_enter()?,
            KeyCode::Tab => self.complete(),
            KeyCode::BackTab => {
                self.mode = self.mode.cycled();
                self.handle.send(Command::SetMode { mode: self.mode });
            }
            KeyCode::Esc => self.on_esc(),
            KeyCode::Backspace => self.editor.backspace(),
            KeyCode::Delete => self.editor.delete(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            KeyCode::Up if self.popup_open() => {
                self.popup = self.popup.checked_sub(1).unwrap_or(slash::COMMANDS.len() - 1);
            }
            KeyCode::Down if self.popup_open() => self.popup += 1,
            KeyCode::Up => self.editor.up(),
            KeyCode::Down => self.editor.down(),
            _ => {}
        }
        Ok(())
    }

    fn popup_open(&self) -> bool {
        !slash::matching(self.editor.text()).is_empty()
    }

    /// Puts the chosen command of the list into the input.
    fn complete(&mut self) {
        let matches = slash::matching(self.editor.text());
        if let Some(c) = matches.get(self.popup % matches.len().max(1)) {
            self.editor.set(&format!("{} ", c.name));
        }
    }

    fn on_ctrl_c(&mut self) {
        if !self.editor.is_empty() {
            self.editor.clear();
        } else if self.busy.is_some() {
            self.handle.cancel();
        } else if self.exit_armed.is_some_and(|at| at.elapsed() < FLASH_FOR) {
            self.quit = true;
        } else {
            self.exit_armed = Some(Instant::now());
            self.flash("Press Ctrl-C again to exit");
        }
    }

    fn on_esc(&mut self) {
        if self.busy.is_some() {
            self.handle.cancel();
            self.queued.clear();
        } else if self.help {
            self.help = false;
        } else if self.popup_open() {
            self.editor.clear();
        }
    }

    fn on_enter(&mut self) -> Result<()> {
        let typed = self.editor.text().trim().to_string();
        let exact = slash::COMMANDS.iter().any(|c| c.name == typed);
        if self.popup_open() && !exact {
            self.complete();
            return Ok(());
        }
        if self.editor.continues_line() {
            return Ok(());
        }
        let text = self.editor.take();
        if text.trim().is_empty() {
            return Ok(());
        }
        if let Some((id, _)) = self.person.take() {
            self.print(&render::user(&text))?;
            if let Some(b) = &mut self.busy {
                b.answered();
            }
            self.handle.send(Command::Answer { id, answer: Answer::Text { text } });
            return Ok(());
        }
        let starts_a_run = matches!(slash::parse(&text), None | Some(Parsed::Core(Command::Start { .. })));
        if self.busy.is_some() && starts_a_run {
            self.queued.push_back(text);
            self.flash("Queued: it goes when this turn ends");
            return Ok(());
        }
        self.submit(&text)
    }

    fn submit(&mut self, text: &str) -> Result<()> {
        let command = match slash::parse(text) {
            None => Command::Start { flow: CHAT.into(), task: text.trim().to_string() },
            Some(Parsed::Core(c)) => c,
            Some(Parsed::Help) => return self.print(&help_lines()),
            Some(Parsed::Exit) => {
                self.quit = true;
                return Ok(());
            }
            Some(Parsed::Usage(why)) => return self.say(&why),
        };
        self.print(&render::user(text.trim()))?;
        if matches!(command, Command::Start { .. }) {
            self.busy = Some(Busy::new());
        }
        self.handle.send(command);
        Ok(())
    }

    fn on_permission_key(&mut self, key: KeyEvent) {
        let Some(p) = &mut self.permission else { return };
        let choice = match key.code {
            KeyCode::Up => {
                p.selected = p.selected.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                p.selected = (p.selected + 1).min(2);
                None
            }
            KeyCode::Char(c @ '1'..='3') => Some(c as usize - '1' as usize),
            KeyCode::Enter => Some(p.selected),
            KeyCode::Esc => Some(2),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.handle.cancel();
                Some(2)
            }
            _ => None,
        };
        let Some(choice) = choice else { return };
        let id = p.id;
        let answer = match choice {
            0 => Answer::Yes,
            1 => Answer::Always,
            _ => Answer::No { say: None },
        };
        self.permission = None;
        if let Some(b) = &mut self.busy {
            b.answered();
        }
        self.handle.send(Command::Answer { id, answer });
    }
}

fn help_lines() -> Vec<Line> {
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
