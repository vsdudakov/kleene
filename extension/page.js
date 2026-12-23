// What kleene does inside a page. `page` is sent to the page whole (chrome.scripting.executeScript), so
// everything it uses is inside it. Elements one can act on get a ref (`data-kleene-ref`), kept across reads.
export async function page(name, args, extensionVersion) {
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
        (el.type !== "password" && el.value) ||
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

  // Overlay state lives in the extension's isolated world for this document.
  const overlayHost = (styles) => {
    const host = document.createElement("div");
    for (const [property, value] of Object.entries({
      all: "initial",
      position: "fixed",
      "z-index": "2147483647",
      "pointer-events": "none",
      ...styles,
    })) {
      host.style.setProperty(property, value, "important");
    }
    return host;
  };
  const keepVisible = (key, overlay) => {
    clearTimeout(overlay.hide);
    overlay.hide = setTimeout(() => {
      overlay.host.remove();
      if (globalThis[key] === overlay) delete globalThis[key];
    }, 1800);
  };
  const accent = "#2ec4b6";
  const showActivity = () => {
    if (document.visibilityState !== "visible") return;
    const key = Symbol.for("kleene.browser.activity");
    let activity = globalThis[key];
    if (!activity?.host.isConnected) {
      activity?.events.abort();
      const inset = 8;
      const host = overlayHost({ top: `${inset}px`, left: "50%", transform: "translateX(-50%)" });
      const shadow = host.attachShadow({ mode: "closed" });
      const tab = document.createElement("button");
      tab.type = "button";
      tab.setAttribute("aria-label", `Move Kleene activity bar, version ${extensionVersion}`);
      tab.setAttribute("aria-description", "Press Enter to start or finish moving. Use the arrow keys to move. Escape resets the position.");
      tab.setAttribute("aria-pressed", "false");
      tab.style.cssText =
        `display: block; box-sizing: border-box; max-width: 100vw; margin: 0; padding: 6px 14px; ` +
        `border: 0; border-radius: 10px; background: ${accent}; color: #1d2b24; ` +
        "font: 600 13px/1.4 system-ui, sans-serif; box-shadow: 0 2px 6px #0004; " +
        "pointer-events: auto; cursor: grab; touch-action: none; user-select: none";
      const status = document.createElement("span");
      status.setAttribute("role", "status");
      tab.append(status);
      shadow.append(tab);

      const place = (left, top) => {
        const bounds = tab.getBoundingClientRect();
        const x = Math.max(0, Math.min(left, document.documentElement.clientWidth - bounds.width));
        const bottom = document.documentElement.clientHeight - bounds.height;
        const y = Math.max(0, Math.min(Math.max(inset, top), bottom));
        host.style.setProperty("transform", "none", "important");
        host.style.setProperty("left", `${x}px`, "important");
        host.style.setProperty("top", `${y}px`, "important");
      };
      const keepOnScreen = () => {
        if (host.style.transform !== "none") return;
        const bounds = tab.getBoundingClientRect();
        place(bounds.left, bounds.top);
      };

      let drag;
      let dragged = false;
      tab.addEventListener("pointerdown", (event) => {
        if (!event.isPrimary || event.button !== 0) return;
        const bounds = tab.getBoundingClientRect();
        dragged = false;
        drag = { id: event.pointerId, x: event.clientX, y: event.clientY, left: bounds.left, top: bounds.top };
        tab.setPointerCapture(event.pointerId);
      });
      tab.addEventListener("pointermove", (event) => {
        if (drag?.id !== event.pointerId) return;
        const dx = event.clientX - drag.x;
        const dy = event.clientY - drag.y;
        dragged ||= Math.hypot(dx, dy) > 4;
        if (dragged) place(drag.left + dx, drag.top + dy);
      });
      tab.addEventListener("lostpointercapture", () => { drag = undefined; });
      tab.addEventListener("click", (event) => {
        if (event.detail && dragged) return;
        tab.setAttribute("aria-pressed", String(tab.getAttribute("aria-pressed") === "false"));
      });
      tab.addEventListener("blur", () => tab.setAttribute("aria-pressed", "false"));
      const directions = { ArrowLeft: [-24, 0], ArrowRight: [24, 0], ArrowUp: [0, -24], ArrowDown: [0, 24] };
      tab.addEventListener("keydown", (event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          host.style.setProperty("left", "50%", "important");
          host.style.setProperty("top", `${inset}px`, "important");
          host.style.setProperty("transform", "translateX(-50%)", "important");
          tab.setAttribute("aria-pressed", "false");
          return;
        }
        const direction = directions[event.key];
        if (tab.getAttribute("aria-pressed") !== "true" || !Array.isArray(direction)) return;
        event.preventDefault();
        event.stopPropagation();
        const bounds = tab.getBoundingClientRect();
        place(bounds.left + direction[0], bounds.top + direction[1]);
      });

      const events = new AbortController();
      window.addEventListener("resize", keepOnScreen, { signal: events.signal });
      document.documentElement.append(host);
      activity = globalThis[key] = { host, status, keepOnScreen, events };
    }

    const updateStatus = (message) => {
      const label = `${message} · v${extensionVersion}`;
      if (activity.status.textContent === label) return;
      activity.status.textContent = label;
      activity.keepOnScreen();
    };
    updateStatus("Kleene is working on this page");
    clearTimeout(activity.idle);
    activity.idle = setTimeout(() => updateStatus("Kleene on this page"), 1800);
  };
  const showCursor = (el, click = false) => {
    if (document.visibilityState !== "visible") return;
    const r = el.getBoundingClientRect();
    const left = Math.max(0, r.left);
    const top = Math.max(0, r.top);
    const right = Math.min(window.innerWidth, r.right);
    const bottom = Math.min(window.innerHeight, r.bottom);
    if (right <= left || bottom <= top) return;

    const x = `${(left + right) / 2}px`;
    const y = `${(top + bottom) / 2}px`;
    const key = Symbol.for("kleene.browser.cursor");
    let cursor = globalThis[key];
    if (!cursor?.host.isConnected) {
      const host = overlayHost({ left: x, top: y, transition: "left 120ms ease-out, top 120ms ease-out" });
      host.setAttribute("aria-hidden", "true");

      const shadow = host.attachShadow({ mode: "closed" });
      const pointer = document.createElement("div");
      pointer.style.cssText = "filter: drop-shadow(0 0 1px white) drop-shadow(0 1px 2px black)";
      const arrow = document.createElement("div");
      arrow.style.cssText =
        `width: 14px; height: 18px; background: ${accent}; ` +
        "clip-path: polygon(0 0, 100% 62%, 55% 68%, 73% 92%, 53% 100%, 36% 74%, 9% 95%)";
      const ring = document.createElement("div");
      ring.style.cssText =
        "position: absolute; left: -10px; top: -10px; width: 20px; height: 20px; " +
        `box-sizing: border-box; border: 2px solid ${accent}; border-radius: 50%; ` +
        "box-shadow: 0 0 0 1px white; opacity: 0";
      pointer.append(arrow);
      shadow.append(ring, pointer);
      document.documentElement.append(host);
      cursor = globalThis[key] = { host, ring };
    }

    cursor.host.style.setProperty("left", x, "important");
    cursor.host.style.setProperty("top", y, "important");
    if (click && !matchMedia("(prefers-reduced-motion: reduce)").matches) cursor.ring.animate(
      [{ opacity: 1, transform: "scale(0.75)" }, { opacity: 0, transform: "scale(2)" }],
      { duration: 650, delay: 120 }
    );
    keepVisible(key, cursor);
    return true;
  };

  // The kinds of field that take typed text as it comes; the others (a date, a colour, a list of options) are set.
  const TYPED = ["", "text", "search", "email", "url", "tel", "password", "number"];
  if (["read", "find", "click", "type", "press", "scroll", "point", "focus"].includes(name)) showActivity();
  switch (name) {
    // Where to click an element, for a click that is the browser's own: the middle of it, brought into view, and
    // whether something else lies over that point (the click would go to it).
    case "point": {
      const el = target(args);
      if (!el) return { error: `No element for ${named(args)}: read the page for refs` };
      el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      if (showCursor(el, !!args.click)) await new Promise((resolve) => setTimeout(resolve, 160));
      if (!el.isConnected) return { error: `Element for ${named(args)} disappeared before the click` };
      const r = el.getBoundingClientRect();
      const [x, y] = [r.x + r.width / 2, r.y + r.height / 2];
      const top = document.elementFromPoint(x, y);
      const covered = !top || !(el === top || el.contains(top) || top.contains(el));
      return { x, y, covered, line: line(el) };
    }
    // The field typing goes to, with what is in it selected, for text that is the browser's own typing; `typed`
    // is whether it is a field that takes typing so.
    case "focus": {
      const el = args.ref != null || args.selector || args.text ? target(args) : document.activeElement;
      if (!el || el === document.body) return { error: `No field for ${named(args)}: read the page for refs` };
      const tag = el.tagName;
      const typed = el.isContentEditable || tag === "TEXTAREA" || (tag === "INPUT" && TYPED.includes(el.type));
      if (!typed || el.disabled || el.readOnly) return { typed: false };
      el.scrollIntoView({ block: "center", behavior: "instant" });
      el.focus();
      showCursor(el);
      if (el.isContentEditable) document.execCommand("selectAll", false);
      else el.select();
      return { typed: document.activeElement === el || el.contains(document.activeElement), line: line(el) };
    }
    case "line": {
      const el = args.ref != null || args.selector || args.text ? target(args) : document.activeElement;
      return el ? line(el) : { error: "the field is gone" };
    }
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
      el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      if (showCursor(el, true)) await new Promise((resolve) => setTimeout(resolve, 160));
      if (!el.isConnected) return { error: `Element for ${named(args)} disappeared before the click` };
      const r = el.getBoundingClientRect();
      const button = { middle: 1, right: 2 }[args.button] ?? 0;
      const at = { bubbles: true, cancelable: true, view: window, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button };
      const fire = (type, more = {}) =>
        el.dispatchEvent(new (type.startsWith("pointer") ? PointerEvent : MouseEvent)(type, { ...at, ...more }));
      const once = (detail) => {
        for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) fire(type, { detail });
      };
      once(1);
      // (The right button opens a menu and the middle one a tab: neither is the click a link follows.)
      if (button === 2) fire("contextmenu");
      else if (button === 1) fire("auxclick", { detail: 1 });
      else el.click();
      if (args.double && button === 0) {
        once(2);
        el.click();
        fire("dblclick", { detail: 2 });
      }
      return `Clicked ${line(el)}`;
    }
    case "type": {
      const el = args.ref != null || args.selector || args.text ? target(args) : document.activeElement;
      if (!el || el === document.body) return { error: `No field for ${named(args)}: read the page for refs` };
      el.scrollIntoView({ block: "center", behavior: "instant" });
      el.focus();
      if (showCursor(el) && args.submit) await new Promise((resolve) => setTimeout(resolve, 160));
      if (!el.isConnected) return { error: `Field for ${named(args)} disappeared before typing` };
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
      // (A chord, `ctrl+shift+k`: its last word is the key, the others are held.)
      const words = String(args.key || "").split("+");
      const key = words.pop() || (words.length ? "+" : "");
      const held = words.map((w) => w.toLowerCase());
      const holds = (...names) => names.some((n) => held.includes(n));
      const mods = {
        ctrlKey: holds("ctrl", "control"),
        shiftKey: holds("shift"),
        altKey: holds("alt", "option"),
        metaKey: holds("cmd", "command", "meta"),
      };
      if (el !== document.body && key !== "Tab" && showCursor(el) && key === "Enter") {
        await new Promise((resolve) => setTimeout(resolve, 160));
        if (!el.isConnected) return { error: "Focused element disappeared before pressing Enter" };
      }
      const codes = { Enter: 13, Escape: 27, Tab: 9, Backspace: 8, ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39, Space: 32 };
      const event = { key: key === "Space" ? " " : key, code: key, keyCode: codes[key] || 0, which: codes[key] || 0, bubbles: true, cancelable: true, ...mods };
      const proceed = el.dispatchEvent(new KeyboardEvent("keydown", event));
      el.dispatchEvent(new KeyboardEvent("keyup", event));
      // (A held key makes it another: shift+Enter is a new line, not the form sent; shift+Tab goes back.)
      const alone = !mods.ctrlKey && !mods.altKey && !mods.metaKey;
      if (proceed && key === "Enter" && alone && !mods.shiftKey && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
      if (proceed && key === "Tab" && alone) {
        const all = elements();
        const at = all.indexOf(el);
        if (all.length) {
          const next = all[(at + (mods.shiftKey ? all.length - 1 : 1)) % all.length];
          next.focus();
          showCursor(next);
        }
      }
      return `Pressed ${args.key} in ${el === document.body ? "the page" : line(el)}`;
    }
    case "scroll": {
      if (args.ref != null || args.selector || args.text) {
        const el = target(args);
        if (!el) return { error: `No element for ${named(args)}` };
        el.scrollIntoView({ block: "center", behavior: "instant" });
        showCursor(el);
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
