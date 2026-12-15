//! `fetch`: a web page, as text. It reaches outside the machine, so the gate treats it as a command.

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

/// The most of a page the model is given.
const MOST_CHARS: usize = 20_000;

pub struct Fetch {
    agent: ureq::Agent,
}

impl Default for Fetch {
    fn default() -> Fetch {
        Fetch { agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build() }
    }
}

impl Tool for Fetch {
    fn spec(&self) -> Spec {
        Spec {
            name: "fetch".into(),
            label: "Fetch".into(),
            description: "Fetch a web page (http or https) as text.".into(),
            parameters: object(json!({"url": {"type": "string"}}), &["url"]),
            effect: Effect::Execute,
            subject: Some("url".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let url = text(args, "url");
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Outcome::failed("Give an http or https `url`.");
        }
        let request = self.agent.get(url);
        let page = place.interrupt.or_stopped(move || {
            request.call().map_err(|e| e.to_string()).and_then(|r| r.into_string().map_err(|e| e.to_string()))
        });
        match page.unwrap_or_else(|| Err("stopped".into())) {
            Ok(body) => Outcome::done(
                text_of(&body).chars().take(MOST_CHARS).collect::<String>(),
                View::Summary(format!("Fetched {url}")),
            ),
            Err(e) => Outcome::failed(format!("Could not fetch {url}: {e}")),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_becomes_its_text() {
        let html = "<html><head><style>x{}</style><script>var a;</script></head><body><h1>Title</h1><p>One &amp; two</p>\n\n\n<p>Three</p></body></html>";
        assert_eq!(text_of(html), "Title One & two\n\nThree");
    }
}
