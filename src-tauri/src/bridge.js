// Fixed page helper for the localhost bridge (see bridge.rs / BRIDGE.md).
// The bridge never sends script text: it only calls this bundled function
// with a JSON argument object `a` describing one of a few fixed operations.
(a) => {
  if (!["http:", "https:"].includes(location.protocol)) {
    return { error: "only HTTP and HTTPS pages are supported" };
  }
  const tidy = (s, n) => String(s || "").replace(/\s+/g, " ").trim().slice(0, n);
  const visible = (e) =>
    e.getClientRects().length > 0 && getComputedStyle(e).visibility === "visible";
  const describe = (e) => ({
    tag: e.tagName.toLowerCase(),
    text: tidy(e.getAttribute("aria-label") || e.innerText || e.placeholder, 100),
  });

  if (a.op === "info") {
    return { url: location.href, title: document.title };
  }

  if (a.op === "read") {
    const text = document.body ? document.body.innerText : "";
    const out = {
      url: location.href,
      title: document.title,
      text: text.slice(0, a.max_chars),
      truncated: text.length > a.max_chars,
    };
    if (a.links) {
      // Visible links, deduplicated by URL, so an agent can pick where to go.
      const seen = new Set();
      out.links = [];
      for (const l of document.querySelectorAll("a[href]")) {
        if (out.links.length >= 200) break;
        if (!/^https?:/.test(l.href) || seen.has(l.href) || !visible(l)) continue;
        seen.add(l.href);
        out.links.push({ text: tidy(l.getAttribute("aria-label") || l.innerText, 100), href: l.href });
      }
    }
    return out;
  }

  // For /wait: is the page loaded, and (if asked) is the element there?
  if (a.op === "probe") {
    const out = { url: location.href, title: document.title, ready: document.readyState === "complete" };
    if (a.selector) {
      try { out.found = !!document.querySelector(a.selector); } catch (_) { return { error: "invalid CSS selector" }; }
    } else if (a.text_match) {
      const want = tidy(a.text_match, 500).toLowerCase();
      out.found = !!document.body && document.body.innerText.toLowerCase().includes(want);
    }
    return out;
  }

  if (a.op === "scroll") {
    if (a.to === "top") scrollTo(0, 0);
    else if (a.to === "bottom") scrollTo(0, document.documentElement.scrollHeight);
    else scrollBy(0, a.pixels === null ? Math.round(innerHeight * 0.8) * (a.up ? -1 : 1) : a.pixels);
    return { scroll_y: Math.round(scrollY), scroll_height: document.documentElement.scrollHeight };
  }

  // Find the target element: by CSS selector, or by visible text.
  const find = () => {
    if (a.selector) {
      let e;
      try { e = document.querySelector(a.selector); } catch (_) { return { error: "invalid CSS selector" }; }
      return e ? { e } : { error: "no element matches selector" };
    }
    if (a.text_match) {
      const want = tidy(a.text_match, 500).toLowerCase();
      const all = Array.from(document.querySelectorAll(
        "a,button,input[type=submit],input[type=button],[role=button],[role=link],[role=tab],[role=menuitem],summary,label"
      )).filter(visible);
      const label = (e) => tidy(e.getAttribute("aria-label") || e.innerText || e.value, 500).toLowerCase();
      const e = all.find((x) => label(x) === want) || all.find((x) => label(x).includes(want));
      return e ? { e } : { error: "no visible clickable element with that text" };
    }
    const e = document.activeElement;
    return e && e !== document.body ? { e } : { error: "no focused element; give a selector" };
  };

  if (a.op === "click") {
    const r = find();
    if (r.error) return r;
    if (!visible(r.e) || r.e.matches('input[type="file"], a[download]')) {
      return { error: "cannot click this element" };
    }
    // keep_page (the chat tab): never follow a link off this page; hand
    // its URL back so the bridge opens it in a new tab instead.
    const link = a.keep_page && r.e.closest("a[href]");
    if (link) {
      const to = new URL(link.href, location.href);
      const here = new URL(location.href);
      to.hash = here.hash = "";
      if (to.href !== here.href) {
        if (!/^https?:$/.test(to.protocol)) return { error: "cannot open this link from the chat" };
        return { open_url: to.href };
      }
    }
    r.e.scrollIntoView({ block: "center" });
    r.e.click();
    return { clicked: describe(r.e) };
  }

  if (a.op === "type") {
    const r = find();
    if (r.error) return r;
    const e = r.e;
    if (!visible(e) || e.matches('input[type="password"], input[type="file"], input[type="hidden"], [autocomplete~="one-time-code"], [autocomplete~="current-password"], [autocomplete~="new-password"]')) {
      return { error: "cannot type into this field" };
    }
    e.focus();
    if (e instanceof HTMLInputElement || e instanceof HTMLTextAreaElement) {
      const proto = e instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      const value = a.append ? e.value + a.text : a.text;
      Object.getOwnPropertyDescriptor(proto, "value").set.call(e, value);
      e.dispatchEvent(new Event("input", { bubbles: true }));
      e.dispatchEvent(new Event("change", { bubbles: true }));
    } else if (e.isContentEditable) {
      if (!a.append) document.execCommand("selectAll", false);
      document.execCommand("insertText", false, a.text);
    } else {
      return { error: "target is not a text field or contenteditable" };
    }
    if (a.submit) {
      const opts = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
      const go = e.dispatchEvent(new KeyboardEvent("keydown", opts));
      e.dispatchEvent(new KeyboardEvent("keyup", opts));
      if (go && e.form) e.form.requestSubmit();
    }
    return { typed: describe(e), submitted: !!a.submit };
  }

  // For /handoff deliver:"chat": type into the page's message box (the
  // last visible textarea or contenteditable, where chat composers live).
  if (a.op === "compose") {
    const boxes = Array.from(document.querySelectorAll('textarea, [contenteditable="true"], [contenteditable=""]'))
      .filter((e) => visible(e) && !e.closest('[aria-hidden="true"]'));
    const e = boxes[boxes.length - 1];
    if (!e) return { error: "no message box on this page" };
    e.focus();
    if (e instanceof HTMLTextAreaElement) {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(e, a.text);
      e.dispatchEvent(new Event("input", { bubbles: true }));
    } else {
      document.execCommand("selectAll", false);
      document.execCommand("insertText", false, a.text);
    }
    if (a.submit) {
      const opts = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
      e.dispatchEvent(new KeyboardEvent("keydown", opts));
      e.dispatchEvent(new KeyboardEvent("keyup", opts));
    }
    return { composed: describe(e), submitted: !!a.submit };
  }

  return { error: "unknown op" };
}
