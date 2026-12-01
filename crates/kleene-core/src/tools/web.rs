//! `fetch`: a web page as text. Off unless the session allows the web
//! (`Config::web`); a call asks first like a command.

use super::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

const MOST_CHARS: usize = 20_000;

pub struct Web {
    enabled: bool,
    agent: ureq::Agent,
}

impl Web {
    pub fn new(enabled: bool) -> Web {
        Web { enabled, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build() }
    }
}

static TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style)[^>]*>.*?</(script|style)>|<[^>]+>").expect("valid regex"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").expect("valid regex"));
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n+").expect("valid regex"));

/// A page's text: tags, scripts and styles out, entities and spacing tidied.
pub fn text_of(html: &str) -> String {
    let text = TAGS.replace_all(html, " ");
    let text = text
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let text = SPACES.replace_all(&text, " ");
    let text: String = text.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    BLANKS.replace_all(&text, "\n\n").trim().to_string()
}

impl ToolProvider for Web {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "fetch".into(),
            label: "Fetch".into(),
            description: "Fetch a web page (http or https) as text.".into(),
            parameters: json!({"type": "object", "properties": {"url": {"type": "string"}}, "required": ["url"]}),
            effect: Effect::Execute,
            subject: Some("url".into()),
        }]
    }

    fn call(&mut self, name: &str, args: &Value, _: &mut CallContext) -> Option<Outcome> {
        if name != "fetch" {
            return None;
        }
        if !self.enabled {
            return Some(Outcome::failed("The web is off in this session (start kleene with --web)."));
        }
        let url = args["url"].as_str().unwrap_or_default();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Some(Outcome::failed("Give an http or https `url`."));
        }
        Some(
            match self
                .agent
                .get(url)
                .call()
                .map_err(|e| e.to_string())
                .and_then(|r| r.into_string().map_err(|e| e.to_string()))
            {
                Ok(body) => {
                    let text: String = text_of(&body).chars().take(MOST_CHARS).collect();
                    Outcome::done(text, ToolView::Summary(format!("fetched {url}")))
                }
                Err(e) => Outcome::failed(format!("Could not fetch {url}: {e}")),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_become_text_and_the_tool_is_off_by_default() {
        let html = "<html><head><style>x{}</style><script>var a;</script></head><body><h1>Title</h1><p>One &amp; two</p>\n\n\n<p>Three</p></body></html>";
        assert_eq!(text_of(html), "Title One & two\n\nThree");
        let mut web = Web::new(false);
        let mut cx = CallContext::new(crate::interrupt::Interrupt::default());
        let out = web.call("fetch", &json!({"url": "https://example.com"}), &mut cx).unwrap();
        assert!(!out.ok && out.for_model.contains("--web"));
    }
}
