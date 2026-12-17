// The engines asked for a search, the first that answers: where, and what on their pages is a result, or a question
// whether a person is searching. (Not Bing: to one it takes for a program it gives results of something else, and
// nothing on the page says so.)
export const ENGINES = [
  {
    name: "DuckDuckGo",
    url: "https://html.duckduckgo.com/html/?q=",
    // (It refuses a longer one; a word that begins with "!" sends the search to another site, unless it is quoted.)
    most: 499,
    bangs: true,
    result: ".result:not(.result--ad):not(.result--no-result)",
    link: "a.result__a",
    title: "a.result__a",
    words: ".result__snippet",
    none: ".no-results",
    asks: "#challenge-form",
  },
  {
    name: "Google",
    url: "https://www.google.com/search?q=",
    most: 2048,
    bangs: false,
    result: "#rso .MjjYud",
    link: "a:has(h3)",
    title: "h3",
    words: ".VwiC3b",
    none: "#topstuff .card-section",
    // (Its question whether a person is searching is a page of its own: /sorry, below.)
  },
];

// The address `engine` is asked `query` at; null when the query is too long for it.
export function asked(engine, query) {
  const words = query.trim().replace(/\s+/g, " ");
  if (words.length > engine.most) return null;
  const said = engine.bangs ? words.replace(/(^| )(![^ ']+)/g, "$1'$2'") : words;
  return engine.url + encodeURIComponent(said);
}

// Sent to the page whole (chrome.scripting.executeScript), so everything it uses is inside it. What the page is:
// "results" (though there may be none), "asks" (whether a person is searching), "consent" (to the engine's cookies),
// or "loading" while it is none of them yet.
export function found(engine) {
  const clean = (text) => (text || "").replace(/\s+/g, " ").trim();
  if (location.hostname.startsWith("consent.")) return { page: "consent", results: [] };
  if (location.hostname.startsWith("sorry.") || location.pathname.startsWith("/sorry")) {
    return { page: "asks", results: [] };
  }
  if (engine.asks && document.querySelector(engine.asks)) return { page: "asks", results: [] };
  // An engine leads to a result through an address of its own, which holds the result's: DuckDuckGo's `uddg`,
  // Google's `/url?q=`. Google's `/goto`, for one it takes for a program, does not tell the result's: none then.
  const address = (link) => {
    const url = new URL(link.href);
    const google = url.hostname.endsWith("google.com");
    if (google && url.pathname === "/goto") return null;
    if (google && url.pathname === "/url") return url.searchParams.get("q") || url.searchParams.get("url");
    return url.searchParams.get("uddg") || url.href;
  };
  const results = [];
  for (const result of document.querySelectorAll(engine.result)) {
    const link = result.querySelector(engine.link);
    const url = link?.href && address(link);
    if (!url) continue;
    const title = clean(result.querySelector(engine.title)?.textContent);
    results.push({ title, url, content: clean(result.querySelector(engine.words)?.textContent) });
  }
  const answered = results.length > 0 || !!document.querySelector(engine.none);
  return { page: answered ? "results" : "loading", results };
}
