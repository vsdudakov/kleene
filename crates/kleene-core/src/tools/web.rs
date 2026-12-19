//! `fetch`: a web page, as text; `web_search`: what a search in the person's Chrome finds, or one made by the program
//! of the agent's model. They reach outside the machine, so the gate treats them as a command.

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

/// The most results of one search, and the most of each one's words.
const MOST_RESULTS: usize = 10;
const MOST_SNIPPET: usize = 500;

/// The tool of kleene's browser server a search in the person's Chrome is made with.
pub const CHROME_SEARCH: &str = "browser__search";

/// Where the agents search the web.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Search {
    /// In the person's Chrome, through kleene's extension ([`CHROME_SEARCH`]).
    Chrome,
    /// By the program of the agent's model (Claude Code, Codex, Cursor's agent), with its own search
    /// ([`ModelSearch`]): an agent whose model is an endpoint's has no `web_search`.
    Model,
}

/// `web_search`.
fn spec() -> Spec {
    Spec {
        name: "web_search".into(),
        label: "WebSearch".into(),
        description: "Search the web: titles, addresses and snippets. Read a page found with `fetch`.".into(),
        parameters: object(json!({"query": {"type": "string"}}), &["query"]),
        effect: Effect::Execute,
        subject: Some("query".into()),
    }
}

/// The parameters of an address that tell a site only where the visit came from: without them it is the same page.
const TRACKING: [&str; 9] = ["gclid", "dclid", "fbclid", "msclkid", "yclid", "mc_cid", "mc_eid", "_hsenc", "_hsmi"];

/// `url` without the parameters that only track ([`TRACKING`], and `utm_…`).
fn untracked(url: &str) -> String {
    let (rest, fragment) = url.split_once('#').map_or((url, None), |(rest, f)| (rest, Some(f)));
    let Some((page, query)) = rest.split_once('?') else { return url.to_string() };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or_default().to_ascii_lowercase();
            !pair.is_empty() && !name.starts_with("utm_") && !TRACKING.contains(&name.as_str())
        })
        .collect();
    let mut url = page.to_string();
    if !kept.is_empty() {
        url = format!("{url}?{}", kept.join("&"));
    }
    fragment.map_or(url.clone(), |f| format!("{url}#{f}"))
}

/// What makes two addresses one page: not their scheme, the case of the host, nor a `/` at the end.
fn same_page(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let at = rest.find(['?', '#']).unwrap_or(rest.len());
    let (place, after) = rest.split_at(at);
    let (host, path) = place.split_once('/').unwrap_or((place, ""));
    format!("{}/{}{after}", host.to_lowercase(), path.trim_end_matches('/'))
}

/// `text` cut at a word to at most [`MOST_SNIPPET`] characters, `…` where it was cut.
fn snippet(text: &str) -> String {
    if text.chars().count() <= MOST_SNIPPET {
        return text.to_string();
    }
    let cut: String = text.chars().take(MOST_SNIPPET).collect();
    let words = cut.rsplit_once(' ').map_or(cut.as_str(), |(words, _)| words);
    format!("{}…", words.trim_end_matches([',', ';', ':', '.', ' ']))
}

/// The results as the model reads them, numbered: one page found twice is listed once, with the longer of its titles
/// and its snippets, at `https` when it was found there.
fn listed(results: &Value) -> Outcome {
    let mut pages: Vec<(String, String, String)> = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for result in results.as_array().into_iter().flatten() {
        let line = |key: &str| text(result, key).split_whitespace().collect::<Vec<_>>().join(" ");
        let (title, url, content) = (line("title"), untracked(&line("url")), line("content"));
        if url.is_empty() {
            continue;
        }
        if let Some(&at) = seen.get(&same_page(&url)) {
            let (old_title, old_url, old_content): &mut (String, String, String) = &mut pages[at];
            if title.len() > old_title.len() {
                *old_title = title;
            }
            if content.len() > old_content.len() {
                *old_content = content;
            }
            if url.starts_with("https://") && !old_url.starts_with("https://") {
                *old_url = url;
            }
        } else {
            seen.insert(same_page(&url), pages.len());
            pages.push((title, url, content));
        }
    }
    let found: Vec<String> = pages
        .iter()
        .take(MOST_RESULTS)
        .enumerate()
        .map(|(i, (title, url, content))| {
            format!("{}. {title}\n   {url}\n   {}", i + 1, snippet(content)).trim_end().to_string()
        })
        .collect();
    let view = match found.len() {
        0 => return Outcome::done("Nothing found.", View::Summary("Nothing found".into())),
        1 => "1 result".to_string(),
        n => format!("{n} results"),
    };
    Outcome::done(found.join("\n"), View::Summary(view))
}

/// `web_search` in the person's Chrome, through the tool of kleene's browser server.
pub struct ChromeSearch(pub Box<dyn Tool>);

impl Tool for ChromeSearch {
    fn spec(&self) -> Spec {
        spec()
    }

    fn call(&mut self, args: &Value, place: &Place, frontend: &dyn Frontend) -> Outcome {
        let query = text(args, "query").trim();
        if query.is_empty() {
            return Outcome::failed("Give `query`.");
        }
        let said = self.0.call(&json!({"query": query}), place, frontend);
        if !said.ok {
            return Outcome::failed(format!("The search failed: {}", said.for_model));
        }
        match serde_json::from_str::<Value>(&said.for_model) {
            Ok(answer) => listed(&answer["results"]),
            Err(e) => Outcome::failed(format!("The search failed: the answer is not JSON ({e})")),
        }
    }
}

/// `web_search` by the program of the agent's model, where the person's Chrome is not
/// ([`crate::model::cli::search`]).
pub struct ModelSearch;

impl Tool for ModelSearch {
    fn spec(&self) -> Spec {
        spec()
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let query = text(args, "query").trim();
        if query.is_empty() {
            return Outcome::failed("Give `query`.");
        }
        // (The model at work now: another may have taken over from the one the agent began with.)
        let Some(program) = crate::model::cli::search::by(&place.model) else {
            return Outcome::failed(format!(
                "The search failed: it is made by the program of the agent's model (Claude Code, Codex, Cursor's \
                 agent), and `{}` is no such program's.",
                place.model
            ));
        };
        match program.search(query, &place.interrupt) {
            Ok(results) => listed(&results),
            Err(why) => Outcome::failed(format!("The search failed: {why}")),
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

    fn place() -> Place {
        Place {
            root: ".".into(),
            interrupt: crate::Interrupt::default(),
            budget: crate::budget::Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Low,
            request: String::new(),
            background: None,
        }
    }

    #[test]
    fn a_page_found_twice_is_listed_once_without_what_tracks_and_a_long_snippet_is_cut_at_a_word() {
        let long = "word ".repeat(150);
        let results = json!([
            {"title": "Vec", "url": "http://A.example/vec/?utm_source=x&page=2&fbclid=y#top", "content": "short"},
            {"title": "Vec in std", "url": "https://a.example/vec?page=2#top", "content": "longer words"},
            {"title": "Other", "url": "https://b.example/?UTM_medium=z", "content": long},
        ]);
        let listed = listed(&results);
        let lines: Vec<&str> = listed.for_model.lines().collect();
        assert_eq!(lines[..4], ["1. Vec in std", "   https://a.example/vec?page=2#top", "   longer words", "2. Other"]);
        assert_eq!(lines[4], "   https://b.example/");
        assert!(lines[5].ends_with("word…") && lines[5].chars().count() <= MOST_SNIPPET + 4, "{}", lines[5]);
        assert_eq!(listed.view, View::Summary("2 results".into()));
        assert_eq!(untracked("https://c.example/p?q=1"), "https://c.example/p?q=1");
    }

    #[test]
    fn a_search_in_chrome_is_a_numbered_list_and_says_what_the_browser_said_when_it_fails() {
        struct Browser;
        impl Tool for Browser {
            fn spec(&self) -> Spec {
                Spec { name: CHROME_SEARCH.into(), ..super::spec() }
            }
            fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
                let found = match text(args, "query") {
                    "rust vec" => {
                        r#"{"results": [{"title": "Vec", "url": "https://a.example/vec", "content": "A growable\n array"},
                            {"title": "No address"}, {"title": "B", "url": "https://b.example"}]}"#
                    }
                    "nothing" => r#"{"results": []}"#,
                    _ => return Outcome::failed("Chrome is not connected"),
                };
                Outcome::done(found, View::Lines(Vec::new()))
            }
        }
        let mut tool = ChromeSearch(Box::new(Browser));
        assert_eq!(tool.spec().name, "web_search");
        let found = tool.call(&json!({"query": " rust vec "}), &place(), &crate::frontend::Nobody);
        assert_eq!(
            found.for_model,
            "1. Vec\n   https://a.example/vec\n   A growable array\n2. B\n   https://b.example"
        );
        assert_eq!(found.view, View::Summary("2 results".into()));
        let none = tool.call(&json!({"query": "nothing"}), &place(), &crate::frontend::Nobody);
        assert_eq!((none.ok, none.for_model.as_str()), (true, "Nothing found."));
        let failed = tool.call(&json!({"query": "else"}), &place(), &crate::frontend::Nobody);
        assert!(!failed.ok && failed.for_model.contains("Chrome is not connected"), "{failed:?}");
    }

    #[test]
    fn a_search_by_the_model_s_program_is_the_same_tool_and_says_when_the_model_has_no_program() {
        let mut tool = ModelSearch;
        assert_eq!(tool.spec().name, "web_search");
        let none = tool.call(&json!({"query": " "}), &place(), &crate::frontend::Nobody);
        assert_eq!((none.ok, none.for_model.as_str()), (false, "Give `query`."));
        let endpoint = Place { model: "inkling-2-mini".into(), ..place() };
        let failed = tool.call(&json!({"query": "rust vec"}), &endpoint, &crate::frontend::Nobody);
        assert!(!failed.ok && failed.for_model.contains("`inkling-2-mini` is no such program's"), "{failed:?}");
    }
}
