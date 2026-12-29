//! The form of an answer as Codex takes one (`--output-schema`), and its answer in that form as the step reads
//! it.

use crate::model::cli::ANSWER;
use serde_json::{Value, json};

/// `schema` as Codex takes one: an object at its root (a list or a choice of forms is put in a member
/// of one), every member of an object required (one that may be absent may be null instead), and no
/// bounds, which it does not take.
pub(super) fn codex_schema(schema: &Value) -> Value {
    /// The schema with every member required (one that may be absent may be null) and no bounds.
    fn strict(schema: &Value) -> Value {
        let Value::Object(map) = schema else { return schema.clone() };
        let mut out = serde_json::Map::new();
        let required: Vec<String> = map
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(String::from))
            .collect();
        for (key, value) in map {
            match key.as_str() {
                "minItems" | "maxItems" | "minimum" | "maximum" | "required" => {}
                "properties" => {
                    let members: serde_json::Map<String, Value> = value
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(name, member)| {
                            let member = strict(member);
                            let member = if required.contains(name) {
                                member
                            } else {
                                json!({"anyOf": [member, {"type": "null"}]})
                            };
                            (name.clone(), member)
                        })
                        .collect();
                    out.insert("required".into(), json!(members.keys().collect::<Vec<_>>()));
                    out.insert(key.clone(), Value::Object(members));
                }
                "items" => {
                    out.insert(key.clone(), strict(value));
                }
                "anyOf" => {
                    out.insert(
                        key.clone(),
                        json!(value.as_array().into_iter().flatten().map(strict).collect::<Vec<_>>()),
                    );
                }
                _ => {
                    out.insert(key.clone(), value.clone());
                }
            }
        }
        // (A value that is fixed has no type written, and Codex asks for one.)
        if !out.contains_key("type") {
            let kind = match out.get("const") {
                Some(Value::Bool(_)) => Some("boolean"),
                Some(Value::String(_)) => Some("string"),
                Some(Value::Number(_)) => Some("number"),
                _ => None,
            };
            if let Some(kind) = kind {
                out.insert("type".into(), json!(kind));
            }
        }
        Value::Object(out)
    }
    let schema = strict(schema);
    if schema["type"] == "object" {
        return schema;
    }
    json!({"type": "object", "additionalProperties": false, "required": [ANSWER], "properties": {ANSWER: schema}})
}

/// The answer as the step reads it: out of the member [`codex_schema`] put it in (`wrapped`), and without the
/// members that were null for absent.
pub(super) fn codex_answer(text: &str, wrapped: bool) -> String {
    /// The value without its null members, at every depth.
    fn bare(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, bare(v))).collect())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(bare).collect()),
            other => other,
        }
    }
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else { return text.to_string() };
    let value = match value {
        Value::Object(mut map) if wrapped && map.len() == 1 && map.contains_key(ANSWER) => {
            map.remove(ANSWER).unwrap_or_default()
        }
        other => other,
    };
    bare(value).to_string()
}
