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
    pub uncertainties: Vec<String>,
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
}
impl From<String> for PlanError {
    fn from(message: String) -> Self {
        Self { message, usage: None }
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
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        let replacement = regex::Regex::new(
            r#"(?i)(?:replace|замени)\s+['"`]([^'"`\r\n]+)['"`]\s+(?:with|на)\s+['"`]([^'"`\r\n]*)['"`]"#,
        )
        .expect("literal replacement grammar")
        .captures(requirement)
        .map(|c| LiteralRule { from: c[1].into(), to: c[2].into() });
        let kind = if replacement.is_some() {
            TaskKind::Bulk
        } else if has(&["review", "ревью", "реценз"]) && !has(&["fix", "repair", "исправ"]) {
            TaskKind::Review
        } else if has(&["find all", "найди все", "audit", "аудит"]) {
            TaskKind::Audit
        } else if has(&["refactor", "рефактор"]) {
            TaskKind::Refactor
        } else if has(&["environment", "окружени", "lockfile", "lock-файл"]) {
            TaskKind::Environment
        } else if has(&["fix", "bug", "исправ", "ошибк", "сломал", "fails", "падает"]) {
            TaskKind::Bug
        } else if has(&["write tests", "add tests", "покрой тест", "напиши тест"]) {
            TaskKind::Tests
        } else if has(&["implement", "add feature", "реализ", "добавь", "разработ"]) {
            TaskKind::Feature
        } else if has(&["explain", "how does", "what does", "объясни", "как работает", "где находится"])
        {
            TaskKind::Explore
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
            },
            usage: None,
            calls: 0,
        })
    }
}
pub struct ModelPlanner<'a>(pub &'a dyn Model);
impl Planner for ModelPlanner<'_> {
    fn plan(&self, requirement: &str, files: &[String], interrupt: &Interrupt) -> Result<Planned, PlanError> {
        let messages = [
            serde_json::json!({"role":"system","content":"Classify the user's coding task into one fixed template and fill its slots. Preserve uncertainty; do not invent preferences, commands or a free-form workflow. Return only the plan_task tool call. Files must come from the supplied list. For bulk literal replacements, include the exact from/to strings in replacement and only files explicitly named by the user. Otherwise replacement is null. Use unknown and explain if an essential decision is missing."}),
            serde_json::json!({"role":"user","content":format!("Request: {requirement}\nFiles: {}", files.iter().take(300).cloned().collect::<Vec<_>>().join(", "))}),
        ];
        let tools = serde_json::json!([{"type":"function","function":{"name":"plan_task","description":"Fill task template slots","parameters":schemars::schema_for!(Slots)}}]);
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
            .map_err(|e| e.to_string())?;
        let parsed = (|| -> Result<Slots, String> {
            if reply.interrupted {
                return Err("Planning interrupted".into());
            }
            let [call] = reply.tool_calls.as_slice() else {
                return Err("Planner must return exactly one schema-bound proposal".into());
            };
            if call.name != "plan_task" {
                return Err("Unexpected planner tool".into());
            }
            let slots: Slots =
                serde_json::from_str(&call.arguments).map_err(|e| format!("Invalid planning schema: {e}"))?;
            if slots.files.iter().any(|p| !files.contains(p)) {
                return Err("Planner named an unobserved file".into());
            }
            Ok(slots)
        })();
        let slots = parsed.map_err(|message| PlanError { message, usage: reply.usage })?;
        Ok(Planned { slots, usage: reply.usage, calls: 1 })
    }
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
        ] {
            let result = RulesPlanner.plan(text, &[], &Interrupt::default()).unwrap();
            assert_eq!(result.slots.kind, wanted);
            assert_eq!(result.calls, 0);
        }
    }
}
