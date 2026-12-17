//! The OpenAI-compatible endpoint: `POST /chat/completions` streamed, `GET /models`.

use super::stream::{Accumulator, Sse, SseItem};
use super::{Delta, Model, ModelError, Reply, Request, repair};
use crate::interrupt::{Interrupt, POLL};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::sync::mpsc;
use std::time::Duration;

pub struct HttpModel {
    base_url: String,
    model: String,
    agent: ureq::Agent,
    profile: super::profile::Profile,
    key: Option<super::Key>,
}

/// The messages with the pictures their tools' results show: a tool's
/// result is text in this format, so the pictures follow the results of a
/// turn as a message of the person's.
fn with_pictures(messages: &[Value]) -> Vec<Value> {
    let pictures = super::images::of_messages(messages);
    let mut out = Vec::with_capacity(messages.len());
    let mut waiting: Vec<Value> = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        out.push(message.clone());
        for picture in &pictures[i] {
            let Ok(bytes) = std::fs::read(picture) else { continue };
            let url = format!("data:{};base64,{}", super::images::media_type(picture), super::images::base64(&bytes));
            waiting.push(json!({"type": "image_url", "image_url": {"url": url}}));
        }
        let more_results = messages.get(i + 1).is_some_and(|next| next["role"] == "tool");
        if !waiting.is_empty() && !more_results {
            let mut parts = vec![json!({"type": "text", "text": "The pictures the results above show:"})];
            parts.append(&mut waiting);
            out.push(json!({"role": "user", "content": parts}));
        }
    }
    out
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
            key: None,
        }
    }

    /// The endpoint's API key, sent with every request; none for a server that asks for none.
    pub fn with_key(mut self, key: Option<super::Key>) -> HttpModel {
        self.key = key;
        self
    }

    /// A request with the key, when there is one.
    fn authorized(&self, request: ureq::Request) -> ureq::Request {
        match &self.key {
            Some(key) => request.set("Authorization", &format!("Bearer {}", key.0)),
            None => request,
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
            .authorized(self.agent.get(&format!("{}/models", self.base_url)))
            .timeout(Duration::from_secs(5))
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
            "messages": if p.vision { with_pictures(request.messages) } else { request.messages.to_vec() },
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        let openai = self.base_url.split_once("://").is_some_and(|(_, rest)| rest.starts_with("api.openai.com/"));
        let field = p.tokens_field.as_deref().unwrap_or(if openai { "max_completion_tokens" } else { "max_tokens" });
        body[field] = json!(max_tokens);
        // (At `OpenAI`'s API a reasoning model refuses sampling other than its own, and any other model refuses an
        // effort: what it refuses is left out, and a sampling of 1 is its own anyway.)
        let reasoning = openai.then(|| openai_reasons(&self.model));
        let sampling = |t: f64| reasoning != Some(true) || (t - 1.0).abs() > f64::EPSILON;
        if let Some(t) = p.temperature.filter(|t| sampling(*t)) {
            body["temperature"] = json!(t);
        }
        if let Some(t) = p.top_p.filter(|t| sampling(*t)) {
            body["top_p"] = json!(t);
        }
        if let Some(field) = p.effort_field.as_ref().filter(|_| reasoning != Some(false)) {
            let effort = p.effort(request.effort);
            // (`OpenAI` names its most `xhigh`.)
            let effort = if openai && effort == "max" { "xhigh".to_string() } else { effort };
            body[field.as_str()] = json!(effort);
        }
        if let Some((name, schema)) = request.schema.filter(|_| p.structured_output) {
            body["response_format"] =
                json!({"type": "json_schema", "json_schema": {"name": name, "strict": true, "schema": schema}});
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
        if interrupt.is_raised() {
            return Ok(Reply { interrupted: true, ..Reply::default() });
        }
        let mut call = self.authorized(self.agent.post(&format!("{}/chat/completions", self.base_url)));
        if let Some(remaining) = interrupt.remaining() {
            call = call.timeout(remaining);
        }
        // (Read on a thread of its own: a server may say nothing until the first token, and the person's stop does
        // not wait for it. The thread ends with the first line nobody takes.)
        let (line, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = match call.send_json(&body) {
                Ok(response) => BufReader::new(response.into_reader()),
                Err(e) => {
                    let _ = line.send(Err(refusal(e)));
                    return;
                }
            };
            loop {
                let mut text = String::new();
                let read = match reader.read_line(&mut text) {
                    Ok(0) => return,
                    Ok(_) => Ok(text),
                    Err(e) => Err(ModelError::Stream(e.to_string())),
                };
                let failed = read.is_err();
                if line.send(read).is_err() || failed {
                    return;
                }
            }
        });
        read_stream(&lines, interrupt, on).map(|reply| with_written_calls(reply, request.tools))
    }
}

/// A small model's reply that wrote its calls as text, with them made calls ([`repair::rescue`]) and their text taken
/// out of its words. Not one cut off at its limit: a call mended of half its arguments would write half a file.
fn with_written_calls(mut reply: Reply, tools: &Value) -> Reply {
    if !reply.tool_calls.is_empty() || reply.interrupted || reply.finish.as_deref() == Some("length") {
        return reply;
    }
    let offered: Vec<String> = tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str().map(String::from))
        .collect();
    let calls = repair::rescue(&reply.content, &offered);
    if !calls.is_empty() {
        reply.content.truncate(reply.content.find("<tool_call>").unwrap_or(0));
        reply.content.truncate(reply.content.trim_end().len());
        reply.tool_calls = calls;
    }
    reply
}

/// Whether a model of `OpenAI`'s API reasons (takes an effort, and no sampling of its own): the o-series and
/// GPT-5 but its chat models.
fn openai_reasons(model: &str) -> bool {
    let model = model.to_lowercase();
    let o_series = model.strip_prefix('o').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    o_series || (model.starts_with("gpt-5") && !model.contains("chat"))
}

fn read_stream(
    lines: &mpsc::Receiver<Result<String, ModelError>>,
    interrupt: &Interrupt,
    on: &mut dyn FnMut(&Delta),
) -> Result<Reply, ModelError> {
    let mut sse = Sse::default();
    let mut acc = Accumulator::default();
    let mut ended = false;
    loop {
        if interrupt.is_raised() {
            acc.reply.interrupted = true;
            break;
        }
        let line = match lines.recv_timeout(POLL) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            // (The answer's end.)
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(String::new()),
        };
        if line.is_err() && interrupt.is_raised() {
            continue;
        }
        let line = line?;
        let over = line.is_empty();
        let item = if over { sse.finish() } else { sse.line(&line) };
        match item {
            Some(SseItem::Data(data)) => {
                let Ok(chunk) = serde_json::from_str::<Value>(&data) else { continue };
                if let Some(error) = chunk.get("error") {
                    return Err(ModelError::Server(error.to_string()));
                }
                acc.chunk(&chunk).iter().for_each(&mut *on);
            }
            Some(SseItem::Done) => {
                ended = true;
                break;
            }
            None if over => break,
            None => {}
        }
    }
    let reply = acc.finish();
    if !reply.interrupted && !ended && reply.finish.is_none() {
        return Err(ModelError::Stream(
            "connection ended before the model completed its response; partial tool calls were discarded".into(),
        ));
    }
    Ok(reply)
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
    fn calls_written_as_text_become_calls_but_not_in_a_cut_reply() {
        let tools = json!([{"type": "function", "function": {"name": "read"}}]);
        let said = "I will look.\n<tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"a\"}}</tool_call>";
        let reply = |finish: &str| Reply { content: said.into(), finish: Some(finish.into()), ..Reply::default() };
        let made = with_written_calls(reply("stop"), &tools);
        assert_eq!((made.content.as_str(), made.tool_calls[0].name.as_str()), ("I will look.", "read"));
        assert_eq!(with_written_calls(reply("length"), &tools).content, said);
        assert!(with_written_calls(reply("stop"), &json!([])).tool_calls.is_empty());
    }

    /// An answer's lines, as the thread that reads them gives them.
    fn lines(text: &str) -> mpsc::Receiver<Result<String, ModelError>> {
        let (line, lines) = mpsc::channel();
        text.split_inclusive('\n').for_each(|l| line.send(Ok(l.to_string())).unwrap());
        lines
    }

    #[test]
    fn a_stop_does_not_wait_for_a_server_that_says_nothing() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let model = HttpModel::new(&format!("http://{}/v1", listener.local_addr().unwrap()), "silent");
        let interrupt = Interrupt::default();
        let raiser = interrupt.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            raiser.raise();
        });
        let request = Request {
            messages: &[json!({"role": "user", "content": "hi"})],
            tools: &Value::Null,
            effort: super::super::Effort::Low,
            max_tokens: 10,
            require_tool: false,
            schema: None,
        };
        let started = std::time::Instant::now();
        assert!(model.complete(&request, &interrupt, &mut |_| {}).unwrap().interrupted);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_eof_without_completion_cannot_execute_a_partial_tool_call() {
        let partial = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"edit\",\"arguments\":\"{}\"}}]}}]}\n\n";
        assert!(read_stream(&lines(partial), &Interrupt::default(), &mut |_| {}).is_err());
        let finished =
            format!("{partial}data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}]}}\n\n");
        assert!(read_stream(&lines(&finished), &Interrupt::default(), &mut |_| {}).is_ok());
    }

    #[test]
    fn an_unreachable_endpoint_reports_the_address_without_retrying() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        let model = HttpModel::new(&url, "test");
        let tools = json!([]);
        let request = Request {
            messages: &[],
            tools: &tools,
            effort: super::super::Effort::None,
            max_tokens: 16,
            require_tool: false,
            schema: None,
        };
        // The old retry loop used up this deadline and returned cancellation.
        let interrupt = Interrupt::default().with_timeout(Duration::from_secs(2));
        let error = model.complete(&request, &interrupt, &mut |_| {}).unwrap_err();
        assert!(matches!(error, ModelError::Unreachable(_)));
        assert!(!interrupt.is_raised());
        assert!(error.to_string().contains(&url));
        assert!(error.to_string().contains("SSH tunnel"));
        assert!(matches!(model.list(), Err(ModelError::Unreachable(_))));
    }

    #[test]
    fn a_connected_endpoint_lists_its_models() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /v1/models "));
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            let body = r#"{"data":[{"id":"test-model"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        assert_eq!(HttpModel::new(&url, "test-model").list().unwrap(), ["test-model"]);
        server.join().unwrap();
    }

    #[test]
    fn a_stream_reads_to_a_reply_and_stops_on_interrupt() {
        let text = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\ndata: [DONE]\n\n";
        let mut seen = Vec::new();
        let reply = read_stream(&lines(text), &Interrupt::default(), &mut |d| seen.push(d.clone())).unwrap();
        assert_eq!(reply.content, "a");
        assert_eq!(seen, vec![Delta::Text("a".into())]);
        let stopped = Interrupt::default();
        stopped.raise();
        assert!(read_stream(&lines(text), &stopped, &mut |_| {}).unwrap().interrupted);
    }

    #[test]
    fn all_named_efforts_reach_the_server_without_translation() {
        let model = HttpModel::new("http://unused/v1", "inkling-2-mini");
        for name in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
            let body = model.body(&Request {
                messages: &[],
                tools: &serde_json::json!([]),
                effort: name.parse().unwrap(),
                max_tokens: 100,
                require_tool: false,
                schema: None,
            });
            assert_eq!(body["reasoning_effort"], name);
        }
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
            schema: None,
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
        assert!(plain.get("response_format").is_none());
        let openai = HttpModel::new("https://api.openai.com/v1", "gpt-5.2").body(&request);
        assert_eq!((openai["max_completion_tokens"].as_u64(), openai.get("max_tokens")), (Some(8192), None));
        assert!(openai.get("temperature").is_none() && openai.get("top_p").is_none());
        assert_eq!(openai["reasoning_effort"], "high");
        let most = Request { effort: super::super::Effort::Max, ..request };
        assert_eq!(HttpModel::new("https://api.openai.com/v1", "o4-mini").body(&most)["reasoning_effort"], "xhigh");
        let chat = HttpModel::new("https://api.openai.com/v1", "gpt-4o").body(&request);
        assert!(chat.get("reasoning_effort").is_none());
        assert_eq!(chat["temperature"].as_f64(), Some(1.0));
        assert!(!openai_reasons("gpt-5-chat-latest") && openai_reasons("o3") && !openai_reasons("omni-moderation"));
        let schema = serde_json::json!({"type": "array", "items": {"type": "string"}});
        let decoded =
            Request { tools: &serde_json::json!([]), require_tool: false, schema: Some(("scope", &schema)), ..request };
        let body = HttpModel::new("http://h/v1", "m").body(&decoded);
        assert_eq!(
            body["response_format"],
            serde_json::json!({"type": "json_schema", "json_schema": {"name": "scope", "strict": true, "schema": schema}})
        );
        let free: super::super::profile::Profile =
            serde_json::from_value(serde_json::json!({"structured_output": false})).unwrap();
        assert!(HttpModel::new("http://h/v1", "m").with_profile(free).body(&decoded).get("response_format").is_none());
        let quiet: super::super::profile::Profile =
            serde_json::from_value(serde_json::json!({"effort_field": null})).unwrap();
        assert!(
            HttpModel::new("http://h/v1", "m").with_profile(quiet).body(&request).get("reasoning_effort").is_none()
        );
    }
}
