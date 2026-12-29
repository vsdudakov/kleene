//! The browser tools the model is given: their names, what they say of themselves and what they take.

use serde_json::{Value, json};

/// A tool: its name, what it does, its arguments, and whether it only reads.
pub(super) struct Tool {
    pub(super) name: &'static str,
    pub(super) description: &'static str,
    pub(super) properties: fn() -> Value,
    pub(super) required: &'static [&'static str],
    pub(super) reads: bool,
}

/// The `tab` argument of a tool that works on one tab.
pub(super) fn tab() -> Value {
    json!({"tab": {"type": "integer", "description": "The tab's id, from tabs or open."}})
}

/// The arguments `more`, with `tab` among them.
fn with_tab(more: &Value) -> Value {
    let mut all = tab();
    all.as_object_mut().expect("an object").extend(more.as_object().expect("an object").clone());
    all
}

/// The arguments that name an element: `ref`, else `selector`, else `text`.
fn target() -> Value {
    json!({
        "ref": {"type": "integer", "description": "The element's ref from read or find."},
        "selector": {"type": "string", "description": "A CSS selector, when there is no ref."},
        "text": {"type": "string", "description": "The element's visible text, when there is neither."}
    })
}

pub(super) const TOOLS: &[Tool] = &[
    Tool {
        name: "tabs",
        description: "List kleene's tabs (its own tab group in the browser): id, title, address, whether active.",
        properties: || json!({}),
        required: &[],
        reads: true,
    },
    Tool {
        name: "open",
        description: "Open a new tab in kleene's tab group, at an address (else a blank page). Returns its id.",
        properties: || json!({"url": {"type": "string"}}),
        required: &[],
        reads: false,
    },
    Tool {
        name: "navigate",
        description: "Go to an address in a tab, or `back` / `forward` / `reload`, and wait for the page to load.",
        properties: || with_tab(&json!({"url": {"type": "string"}})),
        required: &["tab", "url"],
        reads: false,
    },
    Tool {
        name: "read",
        description: "Read a tab's page: its title and address, its visible text, and every element one can act on, each with a ref for click and type. `interactive` lists only those elements.",
        properties: || with_tab(&json!({"interactive": {"type": "boolean"}})),
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "find",
        description: "Find elements of a page by their text, label, placeholder or role; returns them with refs.",
        properties: || with_tab(&json!({"query": {"type": "string"}})),
        required: &["tab", "query"],
        reads: true,
    },
    Tool {
        name: "click",
        description: "Click an element of a page (by ref, selector or visible text), or a point of it (`x`, `y`, as in a screenshot). It is the browser's own click, as a person's. `double` clicks twice; `button` is `left` (usual), `right` or `middle`.",
        properties: || {
            let mut p = with_tab(&target());
            p["x"] =
                json!({"type": "number", "description": "A point's distance from the left of what the tab shows."});
            p["y"] = json!({"type": "number", "description": "A point's distance from its top."});
            p["double"] = json!({"type": "boolean"});
            p["button"] = json!({"type": "string", "enum": ["left", "right", "middle"]});
            p
        },
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "hover",
        description: "Move the mouse over an element of a page (by ref, selector or visible text) or a point of it, for what shows only then: a menu, a tooltip.",
        properties: || {
            let mut p = with_tab(&target());
            p["x"] = json!({"type": "number"});
            p["y"] = json!({"type": "number"});
            p
        },
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "type",
        description: "Type text into a field (by ref, selector or label; else the focused one), replacing what is there; `submit` presses Enter after.",
        properties: || {
            let mut p = with_tab(&target());
            p["value"] = json!({"type": "string", "description": "The text to type."});
            p["submit"] = json!({"type": "boolean"});
            p
        },
        required: &["tab", "value"],
        reads: false,
    },
    Tool {
        name: "press",
        description: "Press a key where the page's focus is: Enter, Escape, Tab, ArrowDown, Backspace, a letter; or a chord: cmd+a, ctrl+shift+k.",
        properties: || with_tab(&json!({"key": {"type": "string"}})),
        required: &["tab", "key"],
        reads: false,
    },
    Tool {
        name: "scroll",
        description: "Scroll a page: `up` / `down` by a screen, `top` / `bottom`, or to an element (ref or selector).",
        properties: || {
            let mut p = with_tab(&target());
            p["to"] = json!({"type": "string"});
            p
        },
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "screenshot",
        description: "A picture of what a tab shows, a pixel for each of the page's own: a point of it is a point `click` takes. Returns the PNG file it is saved to.",
        properties: tab,
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "wait",
        description: "Wait until a page shows a text, or for a number of milliseconds (at most 30000).",
        properties: || with_tab(&json!({"text": {"type": "string"}, "ms": {"type": "integer"}})),
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "javascript",
        description: "Run JavaScript in a page (its own world) and return the value of the last expression as JSON; a promise is waited for.",
        properties: || with_tab(&json!({"code": {"type": "string"}})),
        required: &["tab", "code"],
        reads: false,
    },
    Tool {
        name: "console",
        description: "A tab's console since kleene opened it: what the page logged and the errors it threw, the newest last. `errors` gives the errors and warnings alone; `pattern` those like a regular expression; `clear` empties it after.",
        properties: || {
            with_tab(
                &json!({"errors": {"type": "boolean"}, "pattern": {"type": "string"}, "clear": {"type": "boolean"}}),
            )
        },
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "network",
        description: "A tab's requests since kleene opened it, each with its status, method and address. `failed` gives those that failed or were answered 400 and over; `pattern` those whose address is like a regular expression; `clear` empties the list after.",
        properties: || {
            with_tab(
                &json!({"failed": {"type": "boolean"}, "pattern": {"type": "string"}, "clear": {"type": "boolean"}}),
            )
        },
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "close",
        description: "Close one of kleene's tabs.",
        properties: tab,
        required: &["tab"],
        reads: false,
    },
    // (The core's `web_search` is made of it; the model is not offered it by this name.)
    Tool {
        name: "search",
        description: "Search the web: titles, addresses and snippets.",
        properties: || json!({"query": {"type": "string"}}),
        required: &["query"],
        reads: false,
    },
];
