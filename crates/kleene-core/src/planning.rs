//! Planner interface shared by deterministic rules and schema-bound model slots.
//! Future CLI adapters can supply the same slots without changing the FSM.
use crate::{
    Interrupt,
    artifacts::task::{LiteralRule, TaskKind},
    model::{Effort, Model, Request, Usage},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Slots {
    pub kind: TaskKind,
    pub files: Vec<String>,
    #[serde(default)]
    pub replacement: Option<LiteralRule>,
    pub docs_required: bool,
    /// Essential user decisions that cannot be answered by reading the repository.
    /// Empty for ordinary code inspection, existing tests or implementation details.
    pub uncertainties: Vec<String>,
    /// Repository facts to investigate during implementation, never questions to the user.
    #[serde(default)]
    pub investigations: Vec<String>,
}
pub struct Planned {
    pub slots: Slots,
    pub usage: Option<Usage>,
    pub calls: u32,
}
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct PlanError {
    message: String,
    pub usage: Option<Usage>,
    pub calls: u32,
}
impl From<String> for PlanError {
    fn from(message: String) -> Self {
        Self { message, usage: None, calls: 0 }
    }
}
impl From<&str> for PlanError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}
pub trait Planner {
    fn plan(&self, requirement: &str, files: &[String], interrupt: &Interrupt) -> Result<Planned, PlanError>;
}
pub struct RulesPlanner;
impl Planner for RulesPlanner {
    fn plan(&self, requirement: &str, files: &[String], _: &Interrupt) -> Result<Planned, PlanError> {
        let text = requirement.to_lowercase();
        let has = |words: &[&str]| {
            words.iter().any(|word| {
                if word.is_ascii() {
                    regex::Regex::new(&format!(r"\b{}\b", regex::escape(word)))
                        .expect("escaped intent keyword")
                        .is_match(&text)
                } else {
                    // Russian rules intentionally match inflected word stems.
                    text.contains(word)
                }
            })
        };
        let replacement = regex::Regex::new(
            r#"(?i)(?:replace|замени)\s+['"`]([^'"`\r\n]+)['"`]\s+(?:with|на)\s+['"`]([^'"`\r\n]*)['"`]"#,
        )
        .expect("literal replacement grammar")
        .captures(requirement)
        .map(|c| LiteralRule { from: c[1].into(), to: c[2].into() });
        let kind = if replacement.is_some() {
            TaskKind::Bulk
        } else if has(&["write tests", "add tests", "покрой тест", "напиши тест"]) {
            TaskKind::Tests
        } else if has(&["review", "ревью", "реценз"])
            && !has(&["fix", "repair", "исправ", "implement", "add feature", "реализ", "добавь", "разработ"])
        {
            TaskKind::Review
        } else if has(&["find all", "найди все", "audit", "аудит"]) {
            TaskKind::Audit
        } else if has(&["refactor", "рефактор"])
            || (has(&[
                "same output",
                "preserve behavior",
                "preserving behavior",
                "без изменения поведения",
                "сохранением поведения",
            ]) && has(&["use", "reuse", "replace", "deduplicate", "использ", "замени"])
                && !has(&["fix", "repair", "исправ"]))
        {
            TaskKind::Refactor
        } else if has(&["environment", "окружени", "lockfile", "lock-файл"]) {
            TaskKind::Environment
        } else if has(&["implement", "add feature", "реализ", "добавь", "разработ"]) {
            TaskKind::Feature
        } else if has(&["explain", "how does", "what does", "объясни", "как работает", "где находится"])
        {
            TaskKind::Explore
        } else if has(&["fix", "repair", "bug", "исправ", "ошибк", "сломал", "fails", "падает"])
        {
            TaskKind::Bug
        } else {
            TaskKind::Unknown
        };
        let files = files.iter().filter(|file| requirement.contains(file.as_str())).cloned().collect();
        Ok(Planned {
            slots: Slots {
                kind,
                files,
                replacement,
                docs_required: has(&["readme", "documentation", "документац"]),
                uncertainties: Vec::new(),
                investigations: Vec::new(),
            },
            usage: None,
            calls: 0,
        })
    }
}
pub struct ModelPlanner<'a>(pub &'a dyn Model);
impl Planner for ModelPlanner<'_> {
    fn plan(&self, requirement: &str, files: &[String], interrupt: &Interrupt) -> Result<Planned, PlanError> {
        let mut messages = vec![
            serde_json::json!({"role":"system","content":"Classify the user's coding task into one fixed template and fill its slots. Choose refactor when reusing helpers, removing duplication or changing structure while preserving behavior: its tests may already pass. Choose bug for incorrect behavior or compile/import errors in project code. Choose environment for dependency/tooling setup failures, feature for new behavior, and tests for writing tests without changing implementation. Do not invent preferences, commands or a free-form workflow. Put only essential missing user decisions in uncertainties. Questions about current code, callers, tests, build errors or documentation belong in investigations: the implementation subprocess will inspect the repository. Do not ask the user for facts obtainable from code or verification. Ordinary implementation requests normally have an empty uncertainties list. Return only the plan_task tool call with every field: kind, files, replacement, docs_required, uncertainties, investigations. Files must come from the supplied list. For bulk literal replacements, include the exact from/to strings in replacement and only files explicitly named by the user. Otherwise replacement is null. Use unknown and explain if an essential decision is missing."}),
            serde_json::json!({"role":"user","content":format!("Request: {requirement}\nFiles: {}", files.iter().take(300).cloned().collect::<Vec<_>>().join(", "))}),
        ];
        let tools = serde_json::json!([{"type":"function","function":{"name":"plan_task","description":"Fill task template slots","parameters":schemars::schema_for!(Slots)}}]);
        let mut usage: Option<Usage> = None;
        for calls in 1..=2 {
            let reply = self
                .0
                .complete(
                    &Request {
                        messages: &messages,
                        tools: &tools,
                        effort: Effort::Medium,
                        max_tokens: 1536,
                        require_tool: true,
                    },
                    interrupt,
                    &mut |_| {},
                )
                .map_err(|e| PlanError { message: e.to_string(), usage, calls })?;
            if let Some(used) = reply.usage {
                usage = Some(match usage {
                    None => used,
                    Some(total) => Usage {
                        prompt: total.prompt + used.prompt,
                        completion: total.completion + used.completion,
                        cached: total.cached.zip(used.cached).map(|(a, b)| a + b),
                    },
                });
            }
            let parsed = parse_slots(&reply, files);
            match parsed {
                Ok(slots) => return Ok(Planned { slots, usage, calls }),
                Err(message) if calls == 2 || reply.interrupted || interrupt.is_raised() => {
                    return Err(PlanError { message, usage, calls });
                }
                Err(message) => {
                    let previous = reply.tool_calls.first().map_or(&reply.content, |c| &c.arguments);
                    messages.push(serde_json::json!({"role":"user","content":format!(
                        "The proposal was rejected: {message}. Repair its format using the original request and schema. Return exactly one plan_task call with all fields, including docs_required, uncertainties and investigations. Previous proposal: {}",
                        previous.chars().take(4000).collect::<String>())}));
                }
            }
        }
        unreachable!("bounded planning always returns")
    }
}
fn parse_slots(reply: &crate::model::Reply, files: &[String]) -> Result<Slots, String> {
    if reply.interrupted {
        return Err("Planning interrupted".into());
    }
    let [call] = reply.tool_calls.as_slice() else {
        return Err("Planner must return exactly one schema-bound proposal".into());
    };
    if call.name != "plan_task" {
        return Err("Unexpected planner tool".into());
    }
    let slots: Slots = serde_json::from_str(&call.arguments).map_err(|e| format!("Invalid planning schema: {e}"))?;
    if slots.files.iter().any(|p| !files.contains(p)) {
        return Err("Planner named an unobserved file".into());
    }
    Ok(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_intents_choose_templates_without_a_model() {
        for (text, wanted) in [
            ("исправь ошибку", TaskKind::Bug),
            ("напиши тесты", TaskKind::Tests),
            ("review changes", TaskKind::Review),
            ("do something", TaskKind::Unknown),
            ("Update prefix calculation", TaskKind::Unknown),
            ("Fix prefix calculation", TaskKind::Bug),
            ("Implement review summaries", TaskKind::Feature),
            ("Write tests for a bug in the parser", TaskKind::Tests),
            ("Explain the bug in the parser", TaskKind::Explore),
            ("Reuse the common formatter with the same output", TaskKind::Refactor),
            ("Используй общий форматтер без изменения поведения", TaskKind::Refactor),
        ] {
            let result = RulesPlanner.plan(text, &[], &Interrupt::default()).unwrap();
            assert_eq!(result.slots.kind, wanted);
            assert_eq!(result.calls, 0);
        }
    }
}
