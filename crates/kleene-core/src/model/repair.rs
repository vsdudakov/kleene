//! What a small model gets almost right: tool arguments with raw newlines
//! in strings, a trailing comma or a missing closing brace, and tool calls
//! written as text instead of through the API.

use super::ToolCall;
use serde_json::Value;

/// `text` as JSON, mended where a small model usually breaks it: code
/// fences, raw control characters inside strings, trailing commas, and
/// strings, objects and arrays left open at the end.
pub fn json(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(v) = serde_json::from_str(text) {
        return Some(v);
    }
    let text = text.trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let mut out = String::with_capacity(text.len() + 8);
    let mut open: Vec<char> = Vec::new();
    let (mut in_string, mut escaped) = (false, false);
    for c in text.chars() {
        if in_string {
            match c {
                _ if escaped => {
                    escaped = false;
                    out.push(c);
                }
                '\\' => {
                    escaped = true;
                    out.push(c);
                }
                '"' => {
                    in_string = false;
                    out.push(c);
                }
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => {}
                _ => out.push(c),
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => open.push('}'),
            '[' => open.push(']'),
            '}' | ']' => {
                drop_trailing_comma(&mut out);
                open.pop();
            }
            _ => {}
        }
        out.push(c);
    }
    if in_string {
        out.push('"');
    }
    drop_trailing_comma(&mut out);
    while let Some(close) = open.pop() {
        out.push(close);
    }
    serde_json::from_str(&out).ok()
}

fn drop_trailing_comma(out: &mut String) {
    let kept = out.trim_end().len();
    if out[..kept].ends_with(',') {
        out.truncate(kept - 1);
    }
}

/// Tool calls a reply wrote as text in place of making them, each naming one of `offered`, in order: it ends with
/// `<tool_call>{…}</tool_call>` blocks, or is nothing but JSON objects (a code fence around them allowed). None when
/// anything follows or one of them is no such call: a call quoted in an answer is not to be run.
pub fn rescue(content: &str, offered: &[String]) -> Vec<ToolCall> {
    let written = match content.find(OPEN) {
        Some(at) => tagged(&content[at..]),
        None => bare(content),
    };
    let calls = written.and_then(|objects| {
        objects.into_iter().enumerate().map(|(i, object)| call(i, object, offered)).collect::<Option<Vec<_>>>()
    });
    calls.unwrap_or_default()
}

const OPEN: &str = "<tool_call>";
const CLOSE: &str = "</tool_call>";

/// The object of each block of a text that is `<tool_call>` blocks and nothing else (the closing tag may be left out).
fn tagged(mut text: &str) -> Option<Vec<&str>> {
    let mut found = Vec::new();
    while !text.is_empty() {
        let rest = text.strip_prefix(OPEN)?.trim_start();
        let mut object = first_object(rest)?;
        // (An object left open runs to the end: it stops at its block's closing tag.)
        if !object.ends_with('}') {
            object = object.find(CLOSE).map_or(object, |end| &object[..end]);
        }
        found.push(object);
        let rest = rest[object.len()..].trim_start();
        text = rest.strip_prefix(CLOSE).unwrap_or(rest).trim_start();
    }
    Some(found)
}

/// The objects of a text that is JSON objects and nothing else.
fn bare(content: &str) -> Option<Vec<&str>> {
    let text = content.trim();
    let fenced = text.strip_prefix("```").and_then(|t| t.strip_suffix("```"));
    let mut text = fenced.map_or(text, |t| t.strip_prefix("json").unwrap_or(t)).trim();
    let mut found = Vec::new();
    while !text.is_empty() {
        let object = first_object(text)?;
        found.push(object);
        text = text[object.len()..].trim_start();
    }
    Some(found)
}

/// The object `text` begins with.
fn first_object(text: &str) -> Option<&str> {
    text.starts_with('{').then(|| objects(text).into_iter().next()).flatten()
}

fn call(i: usize, object: &str, offered: &[String]) -> Option<ToolCall> {
    let v = json(object)?;
    let name = v.get("name").and_then(Value::as_str).filter(|name| offered.iter().any(|o| o == name))?;
    let args = v.get("arguments").or_else(|| v.get("parameters")).or_else(|| v.get("args"))?;
    let args = match args {
        Value::String(s) => json(s)?,
        other => other.clone(),
    };
    args.is_object().then(|| ToolCall {
        id: format!("rescued-{i}"),
        name: name.to_string(),
        arguments: args.to_string(),
    })
}

/// Whether a text is whole JSON as it stands, in a code fence or not.
pub fn reads_as_json(content: &str) -> bool {
    let text = content.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```");
    serde_json::from_str::<Value>(text.trim()).is_ok()
}

/// Whether a reply is a tool call written as text, even one too broken to
/// rescue (`{"name"""search", …}`): it opens with an object whose `name` is
/// one of `names` and that has arguments. Such text is never an answer to show;
/// JSON the person asked for (`{"name": "demo", "mode": "read"}`) is one.
pub fn looks_like_call(content: &str, names: &[String]) -> bool {
    let text = content.trim().trim_start_matches("```json").trim_start_matches("```").trim_start();
    let text = text.strip_prefix("<tool_call>").map_or(text, str::trim_start);
    let Some(object) = text.starts_with('{').then(|| objects(text).into_iter().next()).flatten() else {
        return false;
    };
    let Some((_, after)) = object.split_once("\"name\"") else { return false };
    let named = after.trim_start_matches(|c: char| c == ':' || c == '"' || c.is_whitespace());
    names.iter().any(|n| named.strip_prefix(n.as_str()).is_some_and(|rest| rest.starts_with('"')))
        && ["\"arguments\"", "\"parameters\"", "\"args\""].iter().any(|key| object.contains(key))
}

/// The outermost `{…}` spans of a text, strings respected; an object left
/// open runs to the end.
fn objects(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for (i, c) in text.char_indices() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' if depth > 0 => in_string = true,
            '{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    found.push(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    if depth > 0 {
        found.push(&text[start..]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json as j;

    #[test]
    fn broken_arguments_are_mended() {
        assert_eq!(json(r#"{"path": "a.rs", "old": "x"}"#), Some(j!({"path": "a.rs", "old": "x"})));
        assert_eq!(json("{\"old\": \"a\nb\", \"new\": \"c\",}"), Some(j!({"old": "a\nb", "new": "c"})));
        assert_eq!(json(r#"{"path": "a.rs", "lines": [1, 2"#), Some(j!({"path": "a.rs", "lines": [1, 2]})));
        assert_eq!(json(r#"{"path": "a.r"#), Some(j!({"path": "a.r"})));
        assert_eq!(json("```json\n{\"a\": 1}\n```"), Some(j!({"a": 1})));
        assert_eq!(json("not json"), None);
    }

    #[test]
    fn args_alias_still_requires_an_offered_tool_and_object_arguments() {
        let offered = vec!["report_findings".to_string()];
        for key in ["arguments", "parameters", "args"] {
            let value = j!({"name":"report_findings",key:{"findings":[]}});
            let calls = rescue(&value.to_string(), &offered);
            assert_eq!(calls.len(), 1, "{key}");
            assert_eq!(calls[0].args(), j!({"findings":[]}));
        }
        assert!(rescue(r#"{"name":"shell","args":{"command":"echo forbidden"}}"#, &offered).is_empty());
        assert!(rescue(r#"{"name":"report_findings","args":[]}"#, &offered).is_empty());
        assert!(rescue(r#"{"name":"report_findings","arguments":null,"args":{"findings":[]}}"#, &offered).is_empty());
        let calls = rescue(r#"{"name":"report_findings","args":"{\"findings\":[]}"}"#, &offered);
        assert_eq!(calls[0].args(), j!({"findings":[]}));
    }

    #[test]
    fn calls_written_as_text_are_rescued() {
        let offered = vec!["edit".to_string(), "read".to_string()];
        let text = "I will fix it.\n<tool_call>\n{\"name\": \"edit\", \"arguments\": {\"path\": \"a.py\", \"old\": \"x = 1\", \"new\": \"x = 2\"}}\n</tool_call>";
        let calls = rescue(text, &offered);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "edit");
        assert_eq!(calls[0].args()["new"], "x = 2");
        let string_args = r#"```json
{"name": "read", "arguments": "{\"path\": \"b.py\"}"}
```"#;
        assert_eq!(rescue(string_args, &offered)[0].args(), j!({"path": "b.py"}));
        assert!(rescue(r#"{"name": "shell", "arguments": {"command": "ls"}}"#, &offered).is_empty());
        assert!(rescue("Use {braces} in prose", &offered).is_empty());
    }

    #[test]
    fn a_call_quoted_in_an_answer_is_not_one_to_run() {
        let offered = vec!["shell".to_string()];
        let block = r#"<tool_call>{"name": "shell", "arguments": {"command": "rm -r a"}}</tool_call>"#;
        let object = r#"{"name": "shell", "arguments": {"command": "rm -r a"}}"#;
        for quoted in [
            format!("Never write {block} by hand."),
            format!("Such as:\n```\n{block}\n```"),
            format!("Such as:\n```json\n{object}\n```"),
            format!("{object}\nThat would delete the folder."),
            format!("{block}\n<tool_call>{{\"name\": \"other\", \"arguments\": {{}}}}</tool_call>"),
        ] {
            assert!(rescue(&quoted, &offered).is_empty(), "{quoted}");
        }
    }

    #[test]
    fn several_calls_and_a_block_left_open_are_rescued() {
        let offered = vec!["read".to_string()];
        let two = "<tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"a\"}}</tool_call>\n\
                   <tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"</tool_call>\"}}";
        let calls = rescue(two, &offered);
        assert_eq!(
            calls.iter().map(ToolCall::args).collect::<Vec<_>>(),
            [j!({"path": "a"}), j!({"path": "</tool_call>"})]
        );
        let open = "<tool_call>\n{\"name\": \"read\", \"arguments\": {\"path\": \"a\"}\n</tool_call>";
        assert_eq!(rescue(open, &offered)[0].args(), j!({"path": "a"}));
    }

    #[test]
    fn a_broken_call_written_as_text_is_still_recognised() {
        let names = vec!["search".to_string(), "read".to_string()];
        let broken = r#"{"name"""search","args":{"query":"export"}}"#;
        assert!(rescue(broken, &names).is_empty());
        assert!(looks_like_call(broken, &names));
        assert!(looks_like_call("<tool_call>\n{\"name\": \"read\", \"arguments\": {", &names));
        assert!(!looks_like_call(r#"{"name":"Acme","plan":"search"}"#, &["read".to_string()]));
        assert!(!looks_like_call("Use `{\"name\": \"search\"}` to search.", &names));
    }
}
