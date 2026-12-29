//! The programs an artist's work is done with, by what kleene does with each. Two interfaces, each implemented
//! once for a program in that program's folder, and the tools made from them (`tools::engines`,
//! `tools::editors`): a new engine or editor is a new implementation, and no new code in the server.
//!
//! - an [`Engine`] is a game engine with a project on disk: the project is read as files, and the engine is run
//!   on it without its window ([`crate::unity`], [`crate::godot`]);
//! - an [`Editor`] is a program the person has open, with a bridge of kleene's in it: kleene sees what they
//!   see and works where they work ([`crate::blender::live`]).

use crate::bridge::{Link, Open};
use kleene_core::Interrupt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What reading a project found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// Nothing of it is broken.
    pub passes: bool,
    /// What the model is told.
    pub told: String,
}

/// A game engine: its project checked by its files, and the engine itself run without its window.
pub trait Engine: Sync {
    /// The engine in a tool's name and a guide's (`unity`: `unity_check`, `unity_run`, the guide `unity`, the
    /// setting `tools.unity`).
    fn name(&self) -> &'static str;
    /// As a person writes it.
    fn title(&self) -> &'static str;
    /// Names the engine's program from the settings.
    fn locate(&self, program: Option<PathBuf>);
    /// Whether `dir` is a project of this engine.
    fn is_project(&self, dir: &Path) -> bool;
    /// Reads the project as files; the engine is not run.
    fn check(&self, project: &Path) -> Result<Checked, String>;
    /// What `run` may be given to run, as its tool names it (`method`, `script`).
    fn entry(&self) -> &'static str;
    /// Runs the engine on the project without its window, `entry` in it when one is given.
    fn run(
        &self,
        project: &Path,
        entry: Option<&str>,
        args: &[String],
        timeout: Duration,
        interrupt: &Interrupt,
    ) -> Result<String, String>;
    /// What the check's tool says of itself.
    fn about_check(&self) -> &'static str;
    /// What the run's tool says of itself.
    fn about_run(&self) -> &'static str;
    /// How work in a project of this engine is done.
    fn guide(&self) -> &'static str;
    /// What the engine's guide is about, in the list of guides.
    fn guide_is_of(&self) -> &'static str;
    /// Said after any other guide in a project of this engine.
    fn also(&self) -> &'static str;
}

/// What an open editor shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The editor's state, for the model.
    pub told: String,
    /// What the person is on, for the line a person is shown.
    pub on: String,
    /// Why the editor wrote no picture of its view.
    pub no_picture: Option<String>,
}

/// What code run in an open editor did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    /// What it printed.
    pub said: String,
    /// Its failure, as the editor's language says it.
    pub error: Option<String>,
    /// Why the editor wrote no picture of its view after it.
    pub no_picture: Option<String>,
    /// The editor after it.
    pub seen: Seen,
}

/// A program the person has open, with kleene's bridge in it.
pub trait Editor: Sync {
    /// The editor in a tool's name (`blender`: `blender_look`, `blender_live`) and in `kleene art install <name>`.
    fn name(&self) -> &'static str;
    /// As a person writes it.
    fn title(&self) -> &'static str;
    /// How kleene and the bridge find and know each other.
    fn link(&self) -> &'static Link;
    /// Puts the bridge into the person's editor (for an editor whose add-ons are a project's: the project at
    /// `project`); what to tell them, a line each.
    fn install(&self, project: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<Vec<String>, String>;
    /// [`Editor::install`] when nobody asked for it, a tool having found no bridge: what was written, and what of
    /// it the person has to know, for the model to tell them.
    fn install_unasked(&self, project: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<String, String>;
    /// Whether the bridge is in the person's editor (or in the project at `project`).
    fn installed(&self, project: &Path) -> bool;
    /// Makes a bridge that is installed this kleene's own, where it is an older one; where it was written.
    /// Installs nothing.
    fn refresh(&self, project: &Path) -> Option<String>;
    /// How the tools name which of several open editors is meant (`file`, `project`).
    fn chooser(&self) -> &'static str;
    /// The open editor as it is now, its view written as a picture at `shot`.
    fn look(&self, open: &Open, secret: &str, shot: &Path, interrupt: &Interrupt) -> Result<Seen, String>;
    /// Runs `code` in the open editor; its view after, at `shot`.
    fn run(
        &self,
        open: &Open,
        secret: &str,
        code: &str,
        shot: &Path,
        wait: Duration,
        interrupt: &Interrupt,
    ) -> Result<Ran, String>;
    /// What a person can take back of what a run did, said after each.
    fn undo(&self) -> &'static str;
    /// What the look's tool says of itself.
    fn about_look(&self) -> &'static str;
    /// What the live tool says of itself.
    fn about_live(&self) -> &'static str;
}

/// Every engine kleene knows.
pub fn engines() -> &'static [&'static dyn Engine] {
    &[&crate::unity::Unity, &crate::godot::Godot]
}

/// Every editor kleene has a bridge for.
pub fn editors() -> &'static [&'static dyn Editor] {
    &[&crate::blender::live::Blender, &crate::godot::live::Godot, &crate::unity::live::Unity]
}

/// The editor named so.
pub fn editor(name: &str) -> Result<&'static dyn Editor, String> {
    editors().iter().copied().find(|editor| editor.name() == name).ok_or_else(|| {
        format!("no bridge for `{name}`: {}", editors().iter().map(|e| e.name()).collect::<Vec<_>>().join(", "))
    })
}
