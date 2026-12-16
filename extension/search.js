// The engines asked for a search, the first that answers: where, and what on their pages is a result. (Not Bing: to
// one it takes for a program it gives results of something else, and nothing on the page says so.)
export const ENGINES = [
  {
    name: "DuckDuckGo",
    url: "https://html.duckduckgo.com/html/?q=",
    result: ".result:not(.result--ad):not(.result--no-result)",
    link: "a.result__a",
    title: "a.result__a",
    words: ".result__snippet",
    none: ".no-results",
  },
  {
    name: "Google",
    url: "https://www.google.com/search?q=",
    result: "#rso .MjjYud",
    link: "a:has(h3)",
    title: "h3",
    words: ".VwiC3b",
    none: "#topstuff .card-section",
  },
];

// Sent to the page whole (chrome.scripting.executeScript), so everything it uses is inside it. `answered`: it is a
// page of results, though there may be none; else it is something different, as a question whether a person asks.
export function found(engine) {
  const clean = (text) => (text || "").replace(/\s+/g, " ").trim();
  // DuckDuckGo leads to a result through an address of its own, which holds the result's. Google does so only for
  // one it takes for a program, and its address does not tell the result's: none then.
  const address = (link) => {
    const url = new URL(link.href);
    if (url.hostname.endsWith("google.com") && url.pathname === "/goto") return null;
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
  return { answered: results.length > 0 || !!document.querySelector(engine.none), results };
}
