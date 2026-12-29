//! The tools of a game engine, the same for each [`Engine`]: `<engine>_check` reads its project as files, and
//! `<engine>_run` runs the engine on it without its window.

use super::{Art, CallContext, Effect, Outcome, ToolSpec, ToolView, list, object, spec, string, text};
use crate::product::{Engine, engines};
use kleene_core::paths::contained;
use serde_json::{Value, json};

/// The two tools of every engine, as the agent is told of them.
pub(super) fn specs() -> Vec<ToolSpec> {
    let mut all = Vec::new();
    for engine in engines() {
        let (name, title) = (engine.name(), engine.title());
        all.push(spec(
            &format!("{name}_check"),
            &format!("{title} check"),
            Effect::Observe,
            "project",
            engine.about_check(),
            object(json!({"project": string()}), &[]),
        ));
        let mut arguments = json!({"project": string(), "args": list()});
        arguments[engine.entry()] = string();
        all.push(spec(
            &format!("{name}_run"),
            title,
            Effect::Execute,
            "project",
            engine.about_run(),
            object(arguments, &[]),
        ));
    }
    all
}

impl Art {
    /// The call of an engine's tool named `name`; none when it is no engine's.
    pub(super) fn of_engine(&self, name: &str, args: &Value, context: &CallContext) -> Option<Result<Outcome, String>> {
        let (engine, what) = engines().iter().find_map(|engine| {
            let what = name.strip_prefix(engine.name())?.strip_prefix('_')?;
            matches!(what, "check" | "run").then_some((*engine, what))
        })?;
        Some(if what == "check" { self.engine_check(engine, args) } else { self.engine_run(engine, args, context) })
    }

    /// The project a call is of: the folder it names, the project's root when it names none.
    fn engine_project(&self, args: &Value) -> Result<(String, std::path::PathBuf), String> {
        let named = args["project"].as_str().filter(|p| !p.is_empty()).unwrap_or(".");
        let (path, full) = contained(&self.root, named)?;
        Ok((if path.is_empty() { ".".into() } else { path }, full))
    }

    /// An engine's `check` tool: its project read as files, the engine not run.
    ///
    /// # Errors
    ///
    /// When the project is not one of the engine, or cannot be read.
    fn engine_check(&self, engine: &dyn Engine, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.engine_project(args)?;
        let title = engine.title();
        let found = engine.check(&full)?;
        let summary =
            format!("{title} project {path}: {}", if found.passes { "its files hold together" } else { "broken" });
        Ok(Outcome::done(
            format!("The {title} project at {path}, read as files ({title} was not run):\n{}", found.told),
            ToolView::Summary(summary),
        ))
    }

    /// An engine's `run` tool: the engine run on the project without its window, for three timeouts at most.
    ///
    /// # Errors
    ///
    /// When the project is not one of the engine, or the engine fails.
    fn engine_run(&self, engine: &dyn Engine, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.engine_project(args)?;
        let entry = Some(text(args, engine.entry())).filter(|e| !e.is_empty());
        let more: Vec<String> =
            args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let said = engine.run(&full, entry, &more, self.timeout * 3, &context.interrupt)?;
        Ok(Outcome::done(
            said,
            ToolView::Summary(format!(
                "{} ran on {path}{}",
                engine.title(),
                entry.map_or(String::new(), |e| format!(" ({e})"))
            )),
        ))
    }
}
