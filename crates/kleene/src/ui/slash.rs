//! Slash commands: what they are, and what a typed one asks for.

use kleene_core::events::Command;
use kleene_core::model::Effort;

pub struct Slash {
    pub name: &'static str,
    pub args: &'static str,
    pub about: &'static str,
}

pub const COMMANDS: &[Slash] = &[
    Slash { name: "/fix", args: "[task]", about: "run the check and fix what fails" },
    Slash { name: "/review", args: "[description | PR | --base ref]", about: "review changes or described code" },
    Slash { name: "/spike", args: "<description>", about: "investigate a bug with evidence and experiments" },
    Slash {
        name: "/model3d",
        args: "<description>",
        about: "build a 3D model in Blender by sizes, references or photos",
    },
    Slash {
        name: "/texture",
        args: "<description>",
        about: "make a texture: generated, seamless, a normal map, an atlas",
    },
    Slash {
        name: "/optimize",
        args: "<description>",
        about: "make a 3D model lighter for an engine, keeping its shape and UVs",
    },
    Slash {
        name: "/bake",
        args: "<description>",
        about: "bake maps for a model: normals, colour, occlusion; or bake again",
    },
    Slash {
        name: "/render",
        args: "<description>",
        about: "render a model or scene: stills, light, a turnaround or fly-through",
    },
    Slash {
        name: "/unity",
        args: "<description>",
        about: "work in a Unity project: assets, materials, prefabs, scripts, errors",
    },
    Slash { name: "/picture", args: "<description>", about: "work on a picture: remove an object, cut out, upscale" },
    Slash { name: "/implement", args: "<description>", about: "implement, verify and self-review a feature" },
    Slash { name: "/plain", args: "<request>", about: "give it to Claude Code or Codex as it is, no workflow" },
    Slash { name: "/git", args: "<request>", about: "perform a Git operation through MCP" },
    Slash { name: "/service", args: "<request>", about: "query or operate a connected MCP service" },
    Slash { name: "/run", args: "<flow> <task>", about: "run another flow" },
    Slash {
        name: "/bg",
        args: "<task>",
        about: "start an agent in the background (or end /fix, /review with &; or just ask: \"run an agent to …\")",
    },
    Slash { name: "/agents", args: "", about: "list the agents" },
    Slash { name: "/clear", args: "", about: "start a new conversation" },
    Slash { name: "/resume", args: "[id]", about: "list kept conversations, or continue one" },
    Slash { name: "/rewind", args: "[n] [code|chat]", about: "go back to before a turn (esc esc lists them)" },
    Slash {
        name: "/effort",
        args: "<none|minimal|low|medium|high|xhigh|max>",
        about: "default effort; flows choose per stage",
    },
    Slash { name: "/model", args: "[name]", about: "show the models, or switch" },
    Slash { name: "/voice", args: "", about: "talk instead of typing: turns the voice on or off" },
    Slash { name: "/memory", args: "", about: "show the memory blocks" },
    Slash {
        name: "/remember",
        args: "[--me] <text>",
        about: "keep a line for this project (--me: for you, in every project)",
    },
    Slash { name: "/permissions", args: "", about: "show the saved allow and deny rules" },
    Slash { name: "/help", args: "", about: "commands and shortcuts" },
    Slash { name: "/exit", args: "", about: "leave" },
];

const DEFAULT_FIX: &str = kleene_core::flow::CHECK_ONLY_TASK;

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Core(Command),
    Help,
    Exit,
    /// What to tell the person instead.
    Usage(String),
    /// A run for a new agent in the background.
    Background(Command),
    Agents,
    /// Turns the voice on or off.
    Voice,
}

/// The commands whose name starts with what is typed so far.
/// The commands as suggestions: (name, args and about).
pub fn suggestions(typed: &str) -> Vec<(String, String)> {
    matching(typed).iter().map(|c| (c.name.to_string(), format!("{:<26}{}", c.args, c.about))).collect()
}

pub fn matching(typed: &str) -> Vec<&'static Slash> {
    let word = typed.split_whitespace().next().unwrap_or(typed);
    if !word.starts_with('/') || typed.contains(' ') {
        return Vec::new();
    }
    COMMANDS.iter().filter(|c| c.name.starts_with(word)).collect()
}

/// A typed line as a command; `None` when it is a message.
pub fn parse(text: &str) -> Option<Parsed> {
    let text = text.trim();
    if !text.starts_with('/') {
        return None;
    }
    if let Some(front) = text.strip_suffix('&').map(str::trim_end)
        && let Some(Parsed::Core(start @ Command::Start { .. })) = parse(front)
    {
        return Some(Parsed::Background(start));
    }
    let (name, rest) = text.split_once(char::is_whitespace).map_or((text, ""), |(n, r)| (n, r.trim()));
    let start = |flow: &str, task: &str| Parsed::Core(Command::Start { flow: flow.into(), task: task.into() });
    Some(match name {
        "/fix" => start("fix", if rest.is_empty() { DEFAULT_FIX } else { rest }),
        "/review" if rest.is_empty() => start("review", &crate::review_task(None)),
        "/review" if rest.starts_with("--base") => match rest
            .strip_prefix("--base ")
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace))
        {
            Some(base) => start("review", &crate::review_task(Some(base))),
            None => Parsed::Usage("Usage: /review --base <ref>".into()),
        },
        "/review" => start("review", rest),
        "/spike" | "/implement" | "/plain" | "/git" | "/service" | "/model3d" | "/texture" | "/picture"
        | "/optimize" | "/bake" | "/render" | "/unity"
            if rest.is_empty() =>
        {
            Parsed::Usage(format!("Usage: {name} <description>"))
        }
        "/spike" | "/implement" | "/plain" | "/git" | "/service" | "/model3d" | "/texture" | "/picture"
        | "/optimize" | "/bake" | "/render" | "/unity" => start(&name[1..], rest),
        "/run" => match rest.split_once(char::is_whitespace) {
            Some((flow, task)) => start(flow, task.trim()),
            None => Parsed::Usage("Usage: /run <flow> <task>".into()),
        },
        "/bg" if rest.is_empty() => Parsed::Usage("Usage: /bg <task>".into()),
        "/bg" => Parsed::Background(Command::Start { flow: "auto".into(), task: rest.into() }),
        "/agents" => Parsed::Agents,
        "/resume" if rest.is_empty() => Parsed::Core(Command::ListSessions),
        "/resume" => Parsed::Core(Command::Resume { id: Some(rest.into()) }),
        "/rewind" => rewind(rest),
        "/clear" => Parsed::Core(Command::Clear),
        "/effort" => match rest.parse::<Effort>() {
            Ok(effort) => Parsed::Core(Command::SetEffort { effort }),
            Err(why) => Parsed::Usage(why),
        },
        "/model" if rest.is_empty() => Parsed::Core(Command::ListModels),
        "/model" => Parsed::Core(Command::SetModel { model: rest.into() }),
        "/voice" => Parsed::Voice,
        "/memory" => Parsed::Core(Command::ShowMemory),
        "/remember" => {
            // (The whole word: `/remember --merge-base is main` was kept as
            // "rge-base is main", in the memory of every project.)
            let (everywhere, text) = match rest.strip_prefix("--me") {
                Some(text) if text.is_empty() || text.starts_with(char::is_whitespace) => (true, text.trim()),
                _ => (false, rest),
            };
            if text.is_empty() {
                Parsed::Usage("Usage: /remember [--me] <text>".into())
            } else {
                Parsed::Core(Command::Remember { text: text.into(), everywhere })
            }
        }
        "/permissions" => Parsed::Core(Command::ShowPermissions),
        "/help" => Parsed::Help,
        "/exit" | "/quit" => Parsed::Exit,
        other => Parsed::Usage(format!("No command {other}. /help lists them.")),
    })
}

/// `/rewind`, `/rewind 3`, `/rewind 3 code`, `/rewind 3 chat`.
fn rewind(rest: &str) -> Parsed {
    let mut words = rest.split_whitespace();
    let turn = words.next().and_then(|w| w.parse().ok());
    let (code, chat) = match words.next() {
        Some("code") => (true, false),
        Some("chat") => (false, true),
        _ => (true, true),
    };
    Parsed::Core(Command::Rewind { turn, code, chat })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse_with_their_arguments() {
        assert_eq!(parse("hello"), None);
        assert_eq!(parse("/fix"), Some(Parsed::Core(Command::Start { flow: "fix".into(), task: DEFAULT_FIX.into() })));
        assert_eq!(
            parse("/fix the tea price"),
            Some(Parsed::Core(Command::Start { flow: "fix".into(), task: "the tea price".into() }))
        );
        assert_eq!(parse("/effort high"), Some(Parsed::Core(Command::SetEffort { effort: Effort::High })));
        assert_eq!(parse("/effort max"), Some(Parsed::Core(Command::SetEffort { effort: Effort::Max })));
        assert!(matches!(parse("/effort unknown"), Some(Parsed::Usage(_))));
        assert_eq!(parse("/model"), Some(Parsed::Core(Command::ListModels)));
        assert_eq!(
            parse("/review --base main"),
            Some(Parsed::Core(Command::Start {
                flow: "review".into(),
                task: "Review the changes against main.".into()
            }))
        );
        assert_eq!(parse("/quit"), Some(Parsed::Exit));
        assert_eq!(
            parse("/review --base main &"),
            Some(Parsed::Background(Command::Start {
                flow: "review".into(),
                task: "Review the changes against main.".into()
            }))
        );
        assert_eq!(
            parse("/bg look at the parser"),
            Some(Parsed::Background(Command::Start { flow: "auto".into(), task: "look at the parser".into() }))
        );
        assert_eq!(parse("/agents"), Some(Parsed::Agents));
        assert_eq!(
            parse("/remember --me answer in Russian"),
            Some(Parsed::Core(Command::Remember { text: "answer in Russian".into(), everywhere: true }))
        );
        assert_eq!(
            parse("/remember --merge-base is main"),
            Some(Parsed::Core(Command::Remember { text: "--merge-base is main".into(), everywhere: false }))
        );
        assert!(matches!(parse("/remember"), Some(Parsed::Usage(_))));
        assert!(matches!(parse("/remember --me"), Some(Parsed::Usage(_))));
        assert_eq!(
            parse("/rewind 2 code"),
            Some(Parsed::Core(Command::Rewind { turn: Some(2), code: true, chat: false }))
        );
        assert_eq!(parse("/rewind"), Some(Parsed::Core(Command::Rewind { turn: None, code: true, chat: true })));
        assert!(matches!(parse("/nope"), Some(Parsed::Usage(_))));
    }

    #[test]
    fn the_popup_narrows_as_one_types() {
        assert_eq!(matching("/").len(), COMMANDS.len());
        assert_eq!(matching("/e").iter().map(|c| c.name).collect::<Vec<_>>(), ["/effort", "/exit"]);
        assert!(matching("/fix now").is_empty());
        assert!(matching("hi").is_empty());
    }
}
