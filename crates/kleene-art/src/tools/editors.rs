//! The tools of a program the person has open, the same for each [`Editor`]: `<editor>_look` says what is open
//! and shows its view as they see it, and `<editor>_live` runs code there and shows the view after.

use super::{Art, Effect, Outcome, ToolSpec, ToolView, object, spec, string, text};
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
    pub(super) fn of_editor(&self, name: &str, args: &Value) -> Option<Result<Outcome, String>> {
        let (editor, what) = editors().iter().find_map(|editor| {
            let what = name.strip_prefix(editor.name())?.strip_prefix('_')?;
            matches!(what, "look" | "live").then_some((*editor, what))
        })?;
        Some(if what == "look" { self.editor_look(editor, args) } else { self.editor_live(editor, args) })
    }

    /// The picture an editor wrote of its view, kept for the model to look at; its marker.
    fn view_of(&self, editor: &dyn Editor, shot: &Path) -> Result<String, String> {
        match pixels::open(shot) {
            Ok(image) => self.show(&pixels::within(&image.to_rgba8(), images::LONG_SIDE)),
            Err(_) => Ok(format!("(No picture: no view is open in that {}.)", editor.title())),
        }
    }

    fn editor_look(&self, editor: &dyn Editor, args: &Value) -> Result<Outcome, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let shot = dir.path().join("view.png");
        let seen = editor.look(args[editor.chooser()].as_str(), &shot)?;
        let marker = self.view_of(editor, &shot)?;
        let title = editor.title();
        Ok(Outcome::done(
            format!(
                "The {title} the person has open, as it is now:\n{}\nIts view, as they see it:\n{marker}",
                seen.told
            ),
            ToolView::Summary(format!("Looked into the open {title}: {}", seen.on)),
        ))
    }

    fn editor_live(&self, editor: &dyn Editor, args: &Value) -> Result<Outcome, String> {
        let (code, title) = (text(args, "code"), editor.title());
        if code.trim().is_empty() {
            return Err(format!("Give `code`, what to run in the open {title}."));
        }
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let shot = dir.path().join("view.png");
        // (No longer than one run of Blender without a window: the person's own window waits meanwhile.)
        let wait = self.timeout.min(Duration::from_secs(600));
        let ran = editor.run(args[editor.chooser()].as_str(), code, &shot, wait)?;
        let said = ran.said.trim_end();
        if let Some(error) = &ran.error {
            return Err(format!(
                "The code failed in the open {title} (what it did before failing stays, as one undo step):\n{error}\n{said}\nThe {title} now:\n{}",
                ran.seen.told
            ));
        }
        let marker = self.view_of(editor, &shot)?;
        Ok(Outcome::done(
            format!(
                "Ran in the open {title}; one undo of the person's takes it back.{}\nThe {title} now:\n{}\nIts view:\n{marker}",
                if said.is_empty() { String::new() } else { format!(" It printed:\n{said}") },
                ran.seen.told
            ),
            ToolView::Lines(said.lines().map(String::from).collect()),
        ))
    }
}
