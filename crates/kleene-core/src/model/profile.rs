//! What a model's endpoint wants, per model: sampling, how effort is sent,
//! whether `tool_choice` is understood, the reply limit, whether reasoning
//! goes back into the history. Read from the settings files
//! (`{"models": {"<model>": {…}}}`); what a profile leaves out is today's
//! default.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct Profile {
    /// Sent as `temperature`; `null` leaves it to the endpoint.
    pub temperature: Option<f64>,
    /// Sent as `top_p`; `null` leaves it to the endpoint.
    pub top_p: Option<f64>,
    /// The request field effort goes in; `null` sends none.
    pub effort_field: Option<String>,
    /// Effort names as the endpoint wants them (`{"high": "max"}`); a name
    /// not listed is sent as it is.
    pub efforts: BTreeMap<String, String>,
    /// Whether the endpoint understands `tool_choice: "required"`.
    pub tool_choice: bool,
    /// Whether the endpoint decodes to a JSON schema (`response_format` of
    /// type `json_schema`); without it such answers are free text, read leniently.
    pub structured_output: bool,
    /// The most tokens a reply may take, whatever a step asks.
    pub max_tokens: Option<u32>,
    /// The request field the reply limit goes in. `null`: `max_completion_tokens` at `OpenAI`'s own API (its
    /// reasoning models refuse `max_tokens`), `max_tokens` at any other endpoint.
    pub tokens_field: Option<String>,
    /// Whether a reply's reasoning goes back into the history.
    pub replay_reasoning: bool,
    /// Whether `implement` begins with a planning stage of its own before
    /// the work. `null`: not for an agent (`claude`, `codex`), which plans
    /// as it works; yes for an endpoint's model.
    pub plans: Option<bool>,
    /// Whether the model takes pictures (`image_url` parts): those a tool
    /// showed are then sent after its result.
    pub vision: bool,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile {
            temperature: Some(1.0),
            top_p: Some(1.0),
            effort_field: Some("reasoning_effort".into()),
            efforts: BTreeMap::new(),
            tool_choice: true,
            structured_output: true,
            max_tokens: None,
            tokens_field: None,
            replay_reasoning: false,
            plans: None,
            vision: false,
        }
    }
}

impl Profile {
    /// `model`'s profile from the settings files, the later file's keys over
    /// the earlier's; the default where none names it or it does not parse.
    pub fn load(files: &[PathBuf], model: &str) -> Profile {
        let mut merged = serde_json::Map::new();
        for file in files {
            let Ok(text) = std::fs::read_to_string(file) else { continue };
            let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
            if let Some(Value::Object(keys)) = value.get("models").and_then(|m| m.get(model)) {
                merged.extend(keys.clone());
            }
        }
        serde_json::from_value(Value::Object(merged)).unwrap_or_default()
    }

    /// The effort as the endpoint names it.
    pub fn effort(&self, effort: super::Effort) -> String {
        let name = effort.as_str();
        self.efforts.get(name).cloned().unwrap_or_else(|| name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_comes_from_the_settings_and_falls_back_to_today_s() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user.json");
        let project = tmp.path().join("project.json");
        std::fs::write(&user, r#"{"models": {"m": {"temperature": 0.3, "tool_choice": false}}}"#).unwrap();
        std::fs::write(&project, r#"{"models": {"m": {"temperature": 0.5}, "other": {"top_p": 0.9}}}"#).unwrap();
        let p = Profile::load(&[user.clone(), project.clone()], "m");
        assert_eq!(p.temperature, Some(0.5), "the later file wins");
        assert!(!p.tool_choice && p.top_p == Some(1.0));
        assert_eq!(Profile::load(&[user, project], "none"), Profile::default());
        assert_eq!(Profile::default().effort(super::super::Effort::High), "high");
    }
}
