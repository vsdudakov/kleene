//! Slash commands: what they are, and what a typed one asks for. `/fix` and `/review` are messages to the agent
//! in so many words; the rest change the chat itself.

use super::core::Command;
use crate::voice::Who;
use kleene_core::model::Effort;

pub struct Slash {
    pub name: &'static str,
    pub args: &'static str,
    pub about: &'static str,
}

pub const COMMANDS: &[Slash] = &[
    Slash { name: "/fix", args: "[task]", about: "run the check and fix what fails" },
    Slash {
        name: "/review",
        args: "[description | PR | --base ref]",
        about: "review the changes, a pull request or code",
    },
    Slash {
        name: "/bg",
        args: "<task>",
        about: "start an agent in the background (or just ask: \"run an agent to …\")",
    },
    Slash { name: "/agents", args: "", about: "list the agents" },
    Slash { name: "/flow", args: "[name input]", about: "list your flows, or run one (only you run a flow)" },
    Slash { name: "/clear", args: "", about: "start a new conversation" },
    Slash { name: "/resume", args: "[id]", about: "list kept conversations, or continue one" },
    Slash { name: "/rewind", args: "[n] [code|chat]", about: "go back to before a turn (esc esc lists them)" },
    Slash {
        name: "/effort",
        args: "<none|minimal|low|medium|high|xhigh|max>",
        about: "the effort, for the agent and every agent it starts",
    },
    Slash { name: "/plan", args: "[task]", about: "plan mode: look, change nothing, present a plan to approve" },
    Slash { name: "/model", args: "[name]", about: "choose the model: Claude, Codex or an API's" },
    Slash {
        name: "/voice",
        args: "[human|system|off]",
        about: "talk instead of typing: choose who speaks, or turn it off",
    },
    Slash {
        name: "/voice-language",
        args: "[en|ru]",
        about: "the language the voice hears and speaks (en unless chosen)",
    },
    Slash {
        name: "/voice-words",
        args: "[<start> <send>|default]",
        about: "the word that begins a spoken request and the word that sends it",
    },
    Slash { name: "/update", args: "", about: "update kleene, the way it was installed" },
    Slash {
        name: "/layout-switch",
        args: "[on|off]",
        about: "fix words typed in the wrong keyboard layout as you type (ghbdtn → привет)",
    },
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

/// What `/voice-words` asks for, of the words a spoken request stands between.
#[derive(Debug, PartialEq, Eq)]
pub enum VoiceWords {
    Tell,
    /// kleene's own again.
    Own,
    /// The one that begins a request, and the one that sends it.
    Set(String, String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Core(Command),
    Help,
    Exit,
    /// What to tell the person instead.
    Usage(String),
    /// A task for a new agent in the background.
    Background(String),
    Agents,
    /// Opens the card that chooses the model.
    PickModel,
    /// Plan mode; with a task, for that task.
    Plan(String),
    /// Updates kleene.
    Update,
    /// Turns the layout switch on or off (`None`: the other of what it is).
    LayoutSwitch(Option<bool>),
    /// Opens the card that chooses who speaks.
    PickVoice,
    /// Turns the voice on as this one, or off (`None`).
    Voice(Option<Who>),
    /// Sets the voice's language (`en`, `ru`); `None` tells which it is.
    VoiceLanguage(Option<&'static str>),
    VoiceWords(VoiceWords),
}

/// The commands as suggestions: (name, args and about).
pub fn suggestions(typed: &str) -> Vec<(String, String)> {
    matching(typed).iter().map(|c| (c.name.to_string(), format!("{:<26}{}", c.args, c.about))).collect()
}

/// The commands whose name starts with what is typed so far.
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
    let (name, rest) = text.split_once(char::is_whitespace).map_or((text, ""), |(n, r)| (n, r.trim()));
    let start = |task: String| Parsed::Core(Command::Start { task });
    Some(match name {
        "/fix" if rest.is_empty() => start("Run the project's check and fix what fails.".into()),
        "/fix" => start(format!("Fix this: {rest}")),
        "/review" if rest.is_empty() => start("Review the changes.".into()),
        "/review" if rest.starts_with("--base") => match rest
            .strip_prefix("--base ")
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace))
        {
            Some(base) => start(format!("Review the changes against {base}.")),
            None => Parsed::Usage("Usage: /review --base <ref>".into()),
        },
        "/review" => start(format!("Review this: {rest}")),
        "/bg" if rest.is_empty() => Parsed::Usage("Usage: /bg <task>".into()),
        "/bg" => Parsed::Background(rest.into()),
        "/agents" => Parsed::Agents,
        "/flow" => Parsed::Core(Command::Flow { args: rest.into() }),
        "/resume" if rest.is_empty() => Parsed::Core(Command::ListSessions),
        "/resume" => Parsed::Core(Command::Resume { id: Some(rest.into()) }),
        "/clear" => Parsed::Core(Command::Clear),
        "/effort" => match rest.parse::<Effort>() {
            Ok(effort) => Parsed::Core(Command::SetEffort { effort }),
            Err(why) => Parsed::Usage(why),
        },
        "/plan" => Parsed::Plan(rest.into()),
        "/model" if rest.is_empty() => Parsed::PickModel,
        "/model" => Parsed::Core(Command::SetModel { model: rest.into(), endpoint: None }),
        "/voice" => match rest.to_lowercase().as_str() {
            "" => Parsed::PickVoice,
            "off" => Parsed::Voice(None),
            who => who.parse().map_or_else(
                |()| Parsed::Usage("Usage: /voice [human|system|off]".into()),
                |who| Parsed::Voice(Some(who)),
            ),
        },
        "/voice-language" => match rest.to_lowercase().as_str() {
            "" => Parsed::VoiceLanguage(None),
            "en" | "english" => Parsed::VoiceLanguage(Some("en")),
            "ru" | "russian" | "русский" => Parsed::VoiceLanguage(Some("ru")),
            _ => Parsed::Usage("Usage: /voice-language [en|ru]".into()),
        },
        "/voice-words" => match rest.split_whitespace().collect::<Vec<_>>()[..] {
            [] => Parsed::VoiceWords(VoiceWords::Tell),
            ["default"] => Parsed::VoiceWords(VoiceWords::Own),
            [start, end] => Parsed::VoiceWords(VoiceWords::Set(start.into(), end.into())),
            _ => Parsed::Usage("Usage: /voice-words [<start> <send>|default], each one word".into()),
        },
        "/update" => Parsed::Update,
        "/layout-switch" => match rest {
            "" => Parsed::LayoutSwitch(None),
            "on" => Parsed::LayoutSwitch(Some(true)),
            "off" => Parsed::LayoutSwitch(Some(false)),
            _ => Parsed::Usage("Usage: /layout-switch [on|off]".into()),
        },
        "/rewind" => rewind(rest),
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
    fn the_voice_is_human_system_or_off_and_asked_about_with_no_word() {
        assert_eq!(parse("/voice"), Some(Parsed::PickVoice));
        assert_eq!(parse("/voice human"), Some(Parsed::Voice(Some(Who::Human))));
        assert_eq!(parse("/voice System"), Some(Parsed::Voice(Some(Who::System))));
        assert_eq!(parse("/voice off"), Some(Parsed::Voice(None)));
        assert!(matches!(parse("/voice on"), Some(Parsed::Usage(_))));
    }

    #[test]
    fn the_voice_words_are_two_or_kleene_s_own() {
        assert_eq!(parse("/voice-words"), Some(Parsed::VoiceWords(VoiceWords::Tell)));
        assert_eq!(parse("/voice-words default"), Some(Parsed::VoiceWords(VoiceWords::Own)));
        let set = VoiceWords::Set("джарвис".into(), "поехали".into());
        assert_eq!(parse("/voice-words джарвис поехали"), Some(Parsed::VoiceWords(set)));
        assert!(matches!(parse("/voice-words one"), Some(Parsed::Usage(_))));
    }

    #[test]
    fn the_voice_language_is_english_or_russian() {
        assert!(matches!(parse("/voice-language"), Some(Parsed::VoiceLanguage(None))));
        assert!(matches!(parse("/voice-language ru"), Some(Parsed::VoiceLanguage(Some("ru")))));
        assert!(matches!(parse("/voice-language EN"), Some(Parsed::VoiceLanguage(Some("en")))));
        assert!(matches!(parse("/voice-language de"), Some(Parsed::Usage(_))));
    }

    #[test]
    fn plan_mode_takes_a_task_or_none() {
        assert_eq!(parse("/plan"), Some(Parsed::Plan(String::new())));
        assert_eq!(parse("/plan add a login page"), Some(Parsed::Plan("add a login page".into())));
    }

    #[test]
    fn layout_switch_is_turned_on_off_or_over() {
        assert!(matches!(parse("/layout-switch"), Some(Parsed::LayoutSwitch(None))));
        assert!(matches!(parse("/layout-switch on"), Some(Parsed::LayoutSwitch(Some(true)))));
        assert!(matches!(parse("/layout-switch off"), Some(Parsed::LayoutSwitch(Some(false)))));
        assert!(matches!(parse("/layout-switch maybe"), Some(Parsed::Usage(_))));
    }

    #[test]
    fn rewind_and_remember_are_parsed() {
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
    }

    #[test]
    fn commands_parse_with_their_arguments() {
        let start = |task: &str| Some(Parsed::Core(Command::Start { task: task.into() }));
        assert_eq!(parse("hello"), None);
        assert_eq!(parse("/fix"), start("Run the project's check and fix what fails."));
        assert_eq!(parse("/fix the tea price"), start("Fix this: the tea price"));
        assert_eq!(parse("/effort high"), Some(Parsed::Core(Command::SetEffort { effort: Effort::High })));
        assert!(matches!(parse("/effort unknown"), Some(Parsed::Usage(_))));
        assert_eq!(parse("/model"), Some(Parsed::PickModel));
        assert_eq!(parse("/review --base main"), start("Review the changes against main."));
        assert_eq!(parse("/review src/a.rs"), start("Review this: src/a.rs"));
        assert_eq!(parse("/spike"), Some(Parsed::Usage("No command /spike. /help lists them.".into())));
        assert_eq!(parse("/quit"), Some(Parsed::Exit));
        assert_eq!(parse("/bg look at the parser"), Some(Parsed::Background("look at the parser".into())));
        assert_eq!(parse("/agents"), Some(Parsed::Agents));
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
