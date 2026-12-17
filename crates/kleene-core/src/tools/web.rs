//! `fetch`: a web page, as text; `web_search`: what a search service finds. They reach outside the machine, so the
//! gate treats them as a command.

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::model::Key;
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

/// Where the keys of the search services are given: theirs are no command's and no server's to read.
pub const KEY_VARIABLES: [&str; 2] = ["KLEENE_BRAVE_KEY", "KLEENE_TAVILY_KEY"];

/// The tool of kleene's browser server a search in the person's Chrome is made with.
pub const CHROME_SEARCH: &str = "browser__search";

/// Where the agents search the web.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Search {
    Service(SearchService),
    /// In the person's Chrome, through kleene's extension ([`CHROME_SEARCH`]).
    Chrome,
}

/// Who answers a search: a service the person has a key of, or a `SearXNG` instance at its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchService {
    Brave(Key),
    Tavily(Key),
    Searxng(String),
}

/// `web_search` of a service the person named.
pub struct WebSearch {
    service: SearchService,
    /// Where the service is asked.
    address: String,
    agent: ureq::Agent,
}

impl WebSearch {
    pub fn new(service: SearchService) -> WebSearch {
        let address = match &service {
            SearchService::Brave(_) => "https://api.search.brave.com/res/v1/web/search".into(),
            SearchService::Tavily(_) => "https://api.tavily.com/search".into(),
            SearchService::Searxng(url) => format!("{}/search", url.trim_end_matches('/')),
        };
        // (A key goes to its service alone, never on to where an answer points.)
        let redirects = if matches!(service, SearchService::Searxng(_)) { 5 } else { 0 };
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).redirects(redirects).build();
        WebSearch { service, address, agent }
    }

    /// The request to the service, to be sent on a thread of its own. (Its fields, and those of the answer, are the
    /// ones each service documents: Brave's "Web Search", Tavily's "Tavily Search", `SearXNG`'s "Search API".)
    fn request(&self, query: &str) -> impl FnOnce() -> Result<Value, String> + Send + 'static {
        let (request, body) = match &self.service {
            SearchService::Brave(key) => {
                let request = self.agent.get(&self.address).set("X-Subscription-Token", &key.0);
                let request = request.query("q", query).query("count", &MOST_RESULTS.to_string());
                // (Else the words searched for come marked with tags.)
                (request.query("text_decorations", "false"), None)
            }
            SearchService::Tavily(key) => {
                let request = self.agent.post(&self.address).set("Authorization", &format!("Bearer {}", key.0));
                (request, Some(json!({"query": query, "max_results": MOST_RESULTS})))
            }
            SearchService::Searxng(_) => {
                (self.agent.get(&self.address).query("q", query).query("format", "json"), None)
            }
        };
        move || {
            let sent = match body {
                Some(body) => request.send_json(body),
                None => request.call(),
            };
            match sent {
                Ok(response) => response.into_json::<Value>().map_err(|e| format!("the answer is not JSON ({e})")),
                Err(ureq::Error::Status(status, response)) => {
                    Err(format!("{status} {}", response.into_string().unwrap_or_default().trim()))
                }
                Err(e) => Err(e.to_string()),
            }
        }
    }

    /// What went wrong, for the model and the person. The key is never in it, though a service may say it back.
    fn failure(&self, why: &str) -> Outcome {
        let why = match &self.service {
            SearchService::Brave(key) | SearchService::Tavily(key) => why.replace(&key.0, "…"),
            SearchService::Searxng(_) if why.starts_with("403") => {
                "403: the instance does not give its results as JSON (`json` in `search.formats` of its settings.yml)"
                    .to_string()
            }
            SearchService::Searxng(_) => why.to_string(),
        };
        Outcome::failed(format!("The search failed: {why}"))
    }
}

/// `web_search`, whoever answers it.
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

/// The results as the model reads them, numbered; `snippet` names the words of each.
fn listed(results: &Value, snippet: &str) -> Outcome {
    let found: Vec<String> = results
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| !text(r, "url").is_empty())
        .take(MOST_RESULTS)
        .enumerate()
        .map(|(i, r)| {
            let line = |key: &str| text(r, key).split_whitespace().collect::<Vec<_>>().join(" ");
            let snippet: String = line(snippet).chars().take(MOST_SNIPPET).collect();
            format!("{}. {}\n   {}\n   {snippet}", i + 1, line("title"), line("url")).trim_end().to_string()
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
            Ok(answer) => listed(&answer["results"], "content"),
            Err(e) => Outcome::failed(format!("The search failed: the answer is not JSON ({e})")),
        }
    }
}

impl Tool for WebSearch {
    fn spec(&self) -> Spec {
        spec()
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let query = text(args, "query").trim();
        if query.is_empty() {
            return Outcome::failed("Give `query`.");
        }
        let answer = place.interrupt.or_stopped(self.request(query));
        let answer = match answer.unwrap_or_else(|| Err("stopped".into())) {
            Ok(answer) => answer,
            Err(why) => return self.failure(&why),
        };
        let (results, snippet) = match self.service {
            SearchService::Brave(_) => (&answer["web"]["results"], "description"),
            SearchService::Tavily(_) | SearchService::Searxng(_) => (&answer["results"], "content"),
        };
        listed(results, snippet)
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

    /// Asks `service`, answered once by a server of this computer with `status` and `body`: what came of it, and the
    /// request as it was sent.
    fn searched(service: SearchService, status: &str, body: &str) -> (Outcome, String) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\nLocation: {base}/elsewhere\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut asked, mut length) = (String::new(), 0);
            while !asked.ends_with("\r\n\r\n") {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                asked.push_str(&line);
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            asked.push_str(&String::from_utf8(sent).unwrap());
            stream.write_all(answer.as_bytes()).unwrap();
            asked
        });
        let mut tool = match service {
            SearchService::Searxng(_) => WebSearch::new(SearchService::Searxng(format!("{base}/"))),
            keyed => WebSearch { address: format!("{base}/search"), ..WebSearch::new(keyed) },
        };
        let outcome = tool.call(&json!({"query": "rust vec & co"}), &place(), &crate::frontend::Nobody);
        (outcome, server.join().unwrap())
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

    fn key() -> Key {
        Key("secret-key-0123456789".into())
    }

    fn searxng() -> SearchService {
        SearchService::Searxng(String::new())
    }

    #[test]
    fn each_service_is_asked_in_its_own_way_and_what_it_finds_is_a_numbered_list() {
        let found = r#"[{"title": "Vec", "url": "https://a.example/vec", "WORDS": "A growable\n array, Vec<T>"},
            {"title": "No address"}, {"title": "B", "url": "https://b.example"}]"#;
        let listed = "1. Vec\n   https://a.example/vec\n   A growable array, Vec<T>\n2. B\n   https://b.example";
        let brave = format!(r#"{{"web": {{"results": {}}}}}"#, found.replace("WORDS", "description"));
        let others = format!(r#"{{"results": {}}}"#, found.replace("WORDS", "content"));
        for (service, body, line, header, end) in [
            (
                SearchService::Brave(key()),
                &brave,
                "GET /search?q=rust+vec+%26+co&count=10&text_decorations=false ",
                "X-Subscription-Token: secret-key-0123456789\r\n",
                "\r\n\r\n",
            ),
            (
                SearchService::Tavily(key()),
                &others,
                "POST /search ",
                "Authorization: Bearer secret-key-0123456789\r\n",
                r#"{"max_results":10,"query":"rust vec & co"}"#,
            ),
            (searxng(), &others, "GET /search?q=rust+vec+%26+co&format=json ", "Host: ", "\r\n\r\n"),
        ] {
            let (outcome, asked) = searched(service, "200 OK", body);
            assert_eq!((outcome.for_model.as_str(), outcome.ok), (listed, true));
            assert_eq!(outcome.view, View::Summary("2 results".into()));
            assert!(asked.starts_with(line) && asked.contains(header) && asked.ends_with(end), "{asked}");
        }
    }

    #[test]
    fn a_search_in_chrome_is_the_same_tool_and_says_what_the_browser_said_when_it_fails() {
        struct Browser;
        impl Tool for Browser {
            fn spec(&self) -> Spec {
                Spec { name: CHROME_SEARCH.into(), ..super::spec() }
            }
            fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
                match text(args, "query") {
                    "rust" => {
                        let found =
                            r#"{"results": [{"title": "Rust", "url": "https://r.example", "content": "fast"}]}"#;
                        Outcome::done(found, View::Lines(Vec::new()))
                    }
                    _ => Outcome::failed("Chrome is not connected"),
                }
            }
        }
        let mut tool = ChromeSearch(Box::new(Browser));
        assert_eq!(tool.spec().name, "web_search");
        let found = tool.call(&json!({"query": " rust "}), &place(), &crate::frontend::Nobody);
        assert_eq!(found.for_model, "1. Rust\n   https://r.example\n   fast");
        assert_eq!(found.view, View::Summary("1 result".into()));
        let failed = tool.call(&json!({"query": "else"}), &place(), &crate::frontend::Nobody);
        assert!(!failed.ok && failed.for_model.contains("Chrome is not connected"), "{failed:?}");
    }

    #[test]
    fn a_search_that_fails_says_why_and_never_the_key() {
        let said = r#"{"detail": {"error": "no such key: secret-key-0123456789"}}"#;
        let (outcome, _) = searched(SearchService::Tavily(key()), "401 Unauthorized", said);
        assert!(!outcome.ok && outcome.for_model.contains("401") && outcome.for_model.contains("no such key"));
        assert!(!format!("{outcome:?}{:?}", SearchService::Brave(key())).contains("secret-key"), "{outcome:?}");
        // (Followed, the key would go where the answer points; there it would find nobody here.)
        let (outcome, _) = searched(SearchService::Brave(key()), "302 Found", "");
        assert!(!outcome.ok && outcome.for_model.contains("not JSON"), "{outcome:?}");
        let (outcome, _) = searched(searxng(), "403 Forbidden", "<html>");
        assert!(!outcome.ok && outcome.for_model.contains("search.formats"), "{outcome:?}");
        let (outcome, _) = searched(searxng(), "200 OK", r#"{"results": []}"#);
        assert_eq!((outcome.ok, outcome.for_model.as_str()), (true, "Nothing found."));
    }
}
