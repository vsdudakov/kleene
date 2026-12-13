// What kleene does inside a page. `page` is sent to the page whole (chrome.scripting.executeScript), so
// everything it uses is inside it. Elements one can act on get a ref (`data-kleene-ref`), kept across reads.
export function page(name, args) {
  const MAX_TEXT = 20000;
  const INTERACTIVE =
    'a[href], button, input, select, textarea, summary, [role="button"], [role="link"], [role="checkbox"], ' +
    '[role="tab"], [role="menuitem"], [role="option"], [role="switch"], [role="combobox"], [role="textbox"], ' +
    '[contenteditable=""], [contenteditable="true"], [onclick], [tabindex]:not([tabindex="-1"])';

  const visible = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) return false;
    const s = getComputedStyle(el);
    return s.visibility !== "hidden" && s.display !== "none" && s.opacity !== "0";
  };
  let next = Number(document.documentElement.dataset.kleeneNext || 1);
  const ref = (el) => {
    if (!el.dataset.kleeneRef) {
      el.dataset.kleeneRef = String(next++);
      document.documentElement.dataset.kleeneNext = String(next);
    }
    return el.dataset.kleeneRef;
  };
  const clean = (t) => (t || "").replace(/\s+/g, " ").trim();
  const label = (el) => {
    const byFor = el.id && document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
    return clean(
      el.getAttribute("aria-label") ||
        (byFor && byFor.innerText) ||
        (el.closest("label") && el.closest("label").innerText) ||
        el.getAttribute("placeholder") ||
        el.getAttribute("title") ||
        el.getAttribute("alt") ||
        el.innerText ||
        el.value ||
        el.getAttribute("name") ||
        ""
    ).slice(0, 120);
  };
  const line = (el) => {
    const tag = el.tagName.toLowerCase();
    const role = el.getAttribute("role");
    const kind =
      tag === "input" ? `input[${el.type || "text"}]` : role && !["a", "button"].includes(tag) ? role : tag;
    let out = `[ref=${ref(el)}] ${kind} "${label(el)}"`;
    if (tag === "a" && el.href) out += ` → ${el.href.slice(0, 150)}`;
    if (["input", "textarea", "select"].includes(tag) && el.type !== "password" && el.value)
      out += ` value="${clean(el.value).slice(0, 80)}"`;
    if (el.type === "checkbox" || el.type === "radio") out += el.checked ? " (checked)" : " (unchecked)";
    if (el.disabled) out += " (disabled)";
    return out;
  };
  const elements = () => [...document.querySelectorAll(INTERACTIVE)].filter(visible);
  const target = (a) => {
    let el = null;
    if (a.ref != null) el = document.querySelector(`[data-kleene-ref="${Number(a.ref)}"]`);
    else if (a.selector) el = document.querySelector(a.selector);
    else if (a.text) {
      const want = clean(a.text).toLowerCase();
      const all = elements();
      el = all.find((e) => label(e).toLowerCase() === want) || all.find((e) => label(e).toLowerCase().includes(want));
    }
    return el;
  };
  const named = (a) =>
    a.ref != null ? `ref ${a.ref}` : a.selector ? `selector ${a.selector}` : a.text ? `"${a.text}"` : "nothing named";

  switch (name) {
    case "read": {
      const list = elements().map(line);
      const head = `${document.title}\n${location.href}\n`;
      if (args.interactive) return head + "\n" + (list.join("\n") || "(nothing to act on)");
      let text = clean(document.body ? document.body.innerText : "");
      if (text.length > MAX_TEXT) text = text.slice(0, MAX_TEXT) + " … (cut)";
      return `${head}\n${text}\n\nElements:\n${list.join("\n") || "(none)"}`;
    }
    case "find": {
      const want = clean(args.query).toLowerCase();
      const found = elements().filter((e) =>
        [label(e), e.getAttribute("role") || "", e.tagName].join(" ").toLowerCase().includes(want)
      );
      return found.length ? found.slice(0, 50).map(line).join("\n") : `Nothing on the page matches "${args.query}".`;
    }
    case "click": {
      const el = target(args);
      if (!el) return { error: `No element for ${named(args)}: read the page for refs` };
      el.scrollIntoView({ block: "center", inline: "center" });
      const r = el.getBoundingClientRect();
      const at = { bubbles: true, cancelable: true, view: window, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 };
      for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) {
        el.dispatchEvent(new (type.startsWith("pointer") ? PointerEvent : MouseEvent)(type, at));
      }
      el.click();
      return `Clicked ${line(el)}`;
    }
    case "type": {
      const el = args.ref != null || args.selector || args.text ? target(args) : document.activeElement;
      if (!el || el === document.body) return { error: `No field for ${named(args)}: read the page for refs` };
      el.scrollIntoView({ block: "center" });
      el.focus();
      const value = String(args.value ?? "");
      if (el.isContentEditable) {
        document.execCommand("selectAll", false);
        document.execCommand("insertText", false, value);
      } else if (el.tagName === "SELECT") {
        const option = [...el.options].find((o) => o.value === value || clean(o.text) === clean(value));
        if (!option) return { error: `No option "${value}" in ${line(el)}` };
        el.value = option.value;
        el.dispatchEvent(new Event("change", { bubbles: true }));
      } else {
        // React and its kind watch the native setter: set the value through it, then say so.
        const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        const setter = Object.getOwnPropertyDescriptor(proto, "value").set;
        setter.call(el, value);
        el.dispatchEvent(new Event("input", { bubbles: true }));
        el.dispatchEvent(new Event("change", { bubbles: true }));
      }
      if (args.submit) {
        const down = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
        const proceed = el.dispatchEvent(new KeyboardEvent("keydown", down));
        el.dispatchEvent(new KeyboardEvent("keyup", down));
        if (proceed && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
      }
      return `Typed into ${line(el)}${args.submit ? " and pressed Enter" : ""}`;
    }
    case "press": {
      const el = document.activeElement || document.body;
      const key = String(args.key || "");
      const codes = { Enter: 13, Escape: 27, Tab: 9, Backspace: 8, ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39, Space: 32 };
      const event = { key: key === "Space" ? " " : key, code: key, keyCode: codes[key] || 0, which: codes[key] || 0, bubbles: true, cancelable: true };
      const proceed = el.dispatchEvent(new KeyboardEvent("keydown", event));
      el.dispatchEvent(new KeyboardEvent("keyup", event));
      if (proceed && key === "Enter" && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
      if (proceed && key === "Tab") {
        const all = elements();
        const at = all.indexOf(el);
        if (all.length) all[(at + 1) % all.length].focus();
      }
      return `Pressed ${key} in ${el === document.body ? "the page" : line(el)}`;
    }
    case "scroll": {
      if (args.ref != null || args.selector || args.text) {
        const el = target(args);
        if (!el) return { error: `No element for ${named(args)}` };
        el.scrollIntoView({ block: "center" });
        return `Scrolled to ${line(el)}`;
      }
      const to = String(args.to || "down");
      if (to === "top") window.scrollTo(0, 0);
      else if (to === "bottom") window.scrollTo(0, document.documentElement.scrollHeight);
      else window.scrollBy(0, (to === "up" ? -1 : 1) * window.innerHeight * 0.9);
      return `Scrolled ${to}: ${Math.round(window.scrollY)} of ${document.documentElement.scrollHeight - window.innerHeight}`;
    }
    case "wait": {
      const until = Date.now() + Math.min(Number(args.ms) || 10000, 30000);
      const want = args.text ? clean(args.text).toLowerCase() : null;
      return new Promise((resolve) => {
        const look = () => {
          if (want && clean(document.body.innerText).toLowerCase().includes(want)) return resolve(`The page shows "${args.text}".`);
          if (Date.now() >= until) return resolve(want ? { error: `"${args.text}" did not appear` } : `Waited ${args.ms} ms.`);
          setTimeout(look, 250);
        };
        look();
      });
    }
    default:
      return { error: `no page action ${name}` };
  }
}
