//! The OpenAI-compatible endpoint: `POST /chat/completions` streamed, `GET /models`.

use super::stream::{Accumulator, Sse, SseItem};
use super::{Delta, Model, ModelError, Reply, Request};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::time::Duration;

pub struct HttpModel {
    base_url: String,
    model: String,
    agent: ureq::Agent,
    profile: super::profile::Profile,
}

impl HttpModel {
    pub fn new(base_url: &str, model: &str) -> HttpModel {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(600))
            .build();
        HttpModel {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            agent,
            profile: super::profile::Profile::default(),
        }
    }

    /// The model's profile: how requests are shaped for it.
    pub fn with_profile(mut self, profile: super::profile::Profile) -> HttpModel {
        self.profile = profile;
        self
    }

    /// The models the endpoint serves.
    pub fn list(&self) -> Result<Vec<String>, ModelError> {
        let answer: Value = self
            .agent
            .get(&format!("{}/models", self.base_url))
            .call()
            .map_err(refusal)?
            .into_json()
            .map_err(|e| ModelError::Stream(e.to_string()))?;
        let ids = answer["data"].as_array().into_iter().flatten();
        Ok(ids.filter_map(|m| m["id"].as_str().map(String::from)).collect())
    }

    fn body(&self, request: &Request<'_>) -> Value {
        let p = &self.profile;
        let max_tokens = p.max_tokens.map_or(request.max_tokens, |cap| request.max_tokens.min(cap));
        let mut body = json!({
            "model": self.model,
            "messages": request.messages,
            "max_tokens": max_tokens,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if let Some(t) = p.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(t) = p.top_p {
            body["top_p"] = json!(t);
        }
        if let Some(field) = &p.effort_field {
            body[field.as_str()] = json!(p.effort(request.effort));
        }
        if request.tools.as_array().is_some_and(|t| !t.is_empty()) {
            body["tools"] = request.tools.clone();
            if request.require_tool && p.tool_choice {
                body["tool_choice"] = Value::String("required".into());
            }
        }
        body
    }
}

impl Model for HttpModel {
    fn name(&self) -> &str {
        &self.model
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let body = self.body(request);
        let mut tries = 0;
        let response = loop {
            if interrupt.is_raised() {
                return Ok(Reply { interrupted: true, ..Reply::default() });
            }
            let mut call = self.agent.post(&format!("{}/chat/completions", self.base_url));
            if let Some(remaining) = interrupt.remaining() {
                call = call.timeout(remaining);
            }
            match call.send_json(&body).map_err(refusal) {
                // The endpoint may be behind a tunnel that reconnects: wait for it.
                Err(ModelError::Unreachable(_)) if tries < UNREACHABLE_TRIES && !interrupt.is_raised() => {
                    tries += 1;
                    wait(UNREACHABLE_WAIT, interrupt);
                }
                other => break other?,
            }
        };
        read_stream(BufReader::new(response.into_reader()), interrupt, on)
    }
}

/// How long an unreachable endpoint is waited for: 40 × 15 s = 10 minutes.
const UNREACHABLE_TRIES: u32 = 40;
const UNREACHABLE_WAIT: Duration = Duration::from_secs(15);

fn wait(time: Duration, interrupt: &Interrupt) {
    let until = std::time::Instant::now() + time;
    while std::time::Instant::now() < until && !interrupt.is_raised() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_stream(
    mut reader: impl BufRead,
    interrupt: &Interrupt,
    on: &mut dyn FnMut(&Delta),
) -> Result<Reply, ModelError> {
    let mut sse = Sse::default();
    let mut acc = Accumulator::default();
    let mut line = String::new();
    loop {
        if interrupt.is_raised() {
            acc.reply.interrupted = true;
            break;
        }
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| ModelError::Stream(e.to_string()))?;
        let item = if read == 0 { sse.finish() } else { sse.line(&line) };
        match item {
            Some(SseItem::Data(data)) => {
                let Ok(chunk) = serde_json::from_str::<Value>(&data) else { continue };
                if let Some(error) = chunk.get("error") {
                    return Err(ModelError::Stream(error.to_string()));
                }
                acc.chunk(&chunk).iter().for_each(&mut *on);
            }
            Some(SseItem::Done) => break,
            None if read == 0 => break,
            None => {}
        }
    }
    Ok(acc.finish())
}

fn refusal(error: ureq::Error) -> ModelError {
    match error {
        ureq::Error::Status(status, response) => {
            let body = response.into_string().unwrap_or_default().chars().take(300).collect();
            ModelError::Refused { status, body }
        }
        transport @ ureq::Error::Transport(_) => ModelError::Unreachable(transport.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_reads_to_a_reply_and_stops_on_interrupt() {
        let text = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\ndata: [DONE]\n\n";
        let mut seen = Vec::new();
        let reply = read_stream(text.as_bytes(), &Interrupt::default(), &mut |d| seen.push(d.clone())).unwrap();
        assert_eq!(reply.content, "a");
        assert_eq!(seen, vec![Delta::Text("a".into())]);
        let stopped = Interrupt::default();
        stopped.raise();
        assert!(read_stream(text.as_bytes(), &stopped, &mut |_| {}).unwrap().interrupted);
    }

    #[test]
    fn the_profile_shapes_the_request_and_defaults_to_today_s() {
        let tools = serde_json::json!([{"type": "function", "function": {"name": "edit"}}]);
        let messages = [serde_json::json!({"role": "user", "content": "x"})];
        let request = Request {
            messages: &messages,
            tools: &tools,
            effort: super::super::Effort::High,
            max_tokens: 8192,
            require_tool: true,
        };
        let plain = HttpModel::new("http://h/v1", "m").body(&request);
        assert_eq!((plain["temperature"].as_f64(), plain["top_p"].as_f64()), (Some(1.0), Some(1.0)));
        assert_eq!(plain["reasoning_effort"], "high");
        assert_eq!(plain["tool_choice"], "required");
        assert_eq!(plain["max_tokens"], 8192);
        let profile: super::super::profile::Profile = serde_json::from_value(serde_json::json!({
            "temperature": 0.2, "top_p": null, "efforts": {"high": "max"}, "tool_choice": false, "max_tokens": 4096
        }))
        .unwrap();
        let shaped = HttpModel::new("http://h/v1", "m").with_profile(profile).body(&request);
        assert_eq!(shaped["temperature"].as_f64(), Some(0.2));
        assert!(shaped.get("top_p").is_none());
        assert_eq!(shaped["reasoning_effort"], "max");
        assert!(shaped.get("tool_choice").is_none());
        assert_eq!(shaped["max_tokens"], 4096);
        let quiet: super::super::profile::Profile =
            serde_json::from_value(serde_json::json!({"effort_field": null})).unwrap();
        assert!(
            HttpModel::new("http://h/v1", "m").with_profile(quiet).body(&request).get("reasoning_effort").is_none()
        );
    }
}
