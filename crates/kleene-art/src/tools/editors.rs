//! The tools of a program the person has open, the same for each [`Editor`]: `<editor>_look` says what is open
//! and shows its view as they see it, and `<editor>_live` runs code there and shows the view after.

use super::{Art, CallContext, Effect, Outcome, ToolSpec, ToolView, object, spec, string, text};
use crate::bridge::Open;
use crate::pictures::pixels;
use crate::product::{Editor, editors};
use kleene_core::model::images;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// The two tools of every editor, as the agent is told of them.
pub(super) fn specs() -> Vec<ToolSpec> {
    let mut all = Vec::new();
    for editor in editors() {
        let (name, title, chooser) = (editor.name(), editor.title(), editor.chooser());
        let mut which = json!({});
        which[chooser] = string();
        all.push(spec(
            &format!("{name}_look"),
            &format!("Look in {title}"),
            Effect::Observe,
            chooser,
            editor.about_look(),
            object(which.clone(), &[]),
        ));
        which["code"] = string();
        all.push(spec(
            &format!("{name}_live"),
            &format!("{title} (open)"),
            Effect::Execute,
            "code",
            editor.about_live(),
            object(which, &["code"]),
        ));
    }
    all
}

impl Art {
    /// The call of an open editor's tool named `name`; none when it is no editor's.
    pub(super) fn of_editor(&self, name: &str, args: &Value, context: &CallContext) -> Option<Result<Outcome, String>> {
        let (editor, what) = editors().iter().find_map(|editor| {
            let what = name.strip_prefix(editor.name())?.strip_prefix('_')?;
            matches!(what, "look" | "live").then_some((*editor, what))
        })?;
        Some(if what == "look" {
            self.editor_look(editor, args, context)
        } else {
            self.editor_live(editor, args, context)
        })
    }

    /// The open editor a call is of, and its secret. The bridge keeps itself: one of an older kleene is made this
    /// one's first (the third: what to say of it), and where none is installed and none answers, it is
    /// installed, and the failure says what is left to the person.
    fn editor_open(
        &self,
        editor: &dyn Editor,
        args: &Value,
        context: &CallContext,
    ) -> Result<(Open, String, String), String> {
        let (link, title) = (editor.link(), editor.title());
        let renewed = editor.refresh(&self.root).map(|folder| {
            format!(
                "kleene's bridge at {folder} was an older kleene's, and is this one's now: until the person has done \
                 this, the old one answers: {}.",
                link.then
            )
        });
        match link.chosen(args[editor.chooser()].as_str(), &context.interrupt) {
            Ok((open, secret)) => Ok((open, secret, renewed.map_or(String::new(), |said| format!("\n({said})")))),
            Err(unchosen) if !unchosen.none => Err(unchosen.why),
            Err(unchosen) => {
                let why = unchosen.why;
                if let Some(renewed) = renewed {
                    return Err(format!("{why}\n{renewed}"));
                }
                if editor.installed(&self.root) {
                    return Err(format!(
                        "{why}\nkleene's bridge is installed. For the {title} they have open to be seen here, the \
                         person has to {}.",
                        link.then
                    ));
                }
                Err(match editor.install_unasked(&self.root, self.timeout, &context.interrupt) {
                    Ok(installed) => format!(
                        "{why}\nkleene's bridge was not installed, and was installed just now: {installed}. Tell the \
                         person so, and the one thing left to them: to {}. Then ask again.",
                        link.then
                    ),
                    Err(not) => format!("{why}\nkleene's bridge is not installed, and could not be: {not}"),
                })
            }
        }
    }

    /// The picture an editor wrote of its view, kept for the model to look at: its marker, or why there is none.
    pub(super) fn view_of(&self, editor: &dyn Editor, shot: &Path, none: Option<&str>) -> Result<String, String> {
        match pixels::open(shot) {
            Ok(image) => self.show(&pixels::within(&image.to_rgba8(), images::LONG_SIDE)),
            Err(_) => Ok(format!(
                "(No picture of that {}: {}.)",
                editor.title(),
                none.unwrap_or("it wrote none, and did not say why")
            )),
        }
    }

    /// An editor's `look` tool: the open editor's state, and its view as a picture.
    ///
    /// # Errors
    ///
    /// When no open editor answers, or its view cannot be shown.
    fn editor_look(&self, editor: &dyn Editor, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (open, secret, renewed) = self.editor_open(editor, args, context)?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let shot = dir.path().join("view.png");
        let seen = editor.look(&open, &secret, &shot, &context.interrupt)?;
        let marker = self.view_of(editor, &shot, seen.no_picture.as_deref())?;
        let title = editor.title();
        Ok(Outcome::done(
            format!(
                "The {title} the person has open, as it is now:\n{}\nIts view, as they see it:\n{marker}{renewed}",
                seen.told
            ),
            ToolView::Summary(format!("Looked into the open {title}: {}", seen.on)),
        ))
    }

    /// An editor's `live` tool: runs `code` in the open editor and shows it after; ten minutes at most.
    ///
    /// # Errors
    ///
    /// When `code` is empty, or the open editor cannot be reached.
    fn editor_live(&self, editor: &dyn Editor, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (code, title) = (text(args, "code"), editor.title());
        if code.trim().is_empty() {
            return Err(format!("Give `code`, what to run in the open {title}."));
        }
        let (open, secret, renewed) = self.editor_open(editor, args, context)?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let shot = dir.path().join("view.png");
        // (No longer than one run of Blender without a window: the person's own window waits meanwhile.)
        let wait = self.timeout.min(Duration::from_secs(600));
        let ran = editor.run(&open, &secret, code, &shot, wait, &context.interrupt)?;
        let said = ran.said.trim_end();
        if let Some(error) = &ran.error {
            return Err(format!(
                "The code failed in the open {title} (what it did before failing stays):\n{error}\n{said}\nThe {title} now:\n{}",
                ran.seen.told
            ));
        }
        let marker = self.view_of(editor, &shot, ran.no_picture.as_deref())?;
        Ok(Outcome::done(
            format!(
                "Ran in the open {title}. {}{}\nThe {title} now:\n{}\nIts view:\n{marker}{renewed}",
                editor.undo(),
                if said.is_empty() { String::new() } else { format!(" It said:\n{said}") },
                ran.seen.told
            ),
            ToolView::Lines(said.lines().map(String::from).collect()),
        ))
    }
}
