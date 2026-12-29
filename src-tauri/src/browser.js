// Fixed page helper for Muse's browser tools (see browser.rs).
// The app never sends script text: it only calls this bundled function
// with a JSON argument object `a` describing one of a few fixed operations.
(a) => {
  // The app's own light chat counts as a page, so it can be read like one.
  const lightChat = location.protocol === "tauri:" && location.pathname === "/chat.html";
  if (!["http:", "https:"].includes(location.protocol) && !lightChat) {
    return { error: "only HTTP and HTTPS pages are supported" };
  }
  const tidy = (s, n) => String(s || "").replace(/\s+/g, " ").trim().slice(0, n);
  const showCursor = (element, action) => {
    if (!a.muse_cursor) return;
    try {
      const rect = element.getBoundingClientRect();
      const scrolling = action === "Scroll";
      const middleX = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
      const middleY = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
      const x = Math.max(0, Math.min(innerWidth - 1, scrolling ? rect.right - 24 : middleX));
      const y = Math.max(0, Math.min(innerHeight - 1, middleY));
      const target = action === "Click" ? tidy(describe(element).text, 32) : "";
      const label = [tidy(a.muse_cursor, 30), action, target].filter(Boolean).join(" · ");
      const canvas = document.createElement("canvas");
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      const font = "600 12px system-ui, sans-serif";
      ctx.font = font;
      const labelWidth = Math.ceil(ctx.measureText(label).width) + 16;
      const width = labelWidth + 36;
      const height = 59;
      const left = Math.max(0, Math.min(x - 16, innerWidth - width));
      const top = Math.max(0, Math.min(y - 16, innerHeight - height));
      const px = x - left;
      const py = y - top;
      const bx = Math.max(0, Math.min(px + 14, width - labelWidth));
      const by = py + 42 > height ? py - 24 : py + 17;
      const scale = Math.max(1, devicePixelRatio);
      canvas.width = Math.ceil(width * scale);
      canvas.height = Math.ceil(height * scale);
      ctx.scale(scale, scale);
      ctx.fillStyle = "#b6c9ff";
      ctx.strokeStyle = "#162342";
      ctx.lineWidth = 2;
      if (action === "Click") {
        ctx.beginPath();
        ctx.arc(px, py, 10, 0, Math.PI * 2);
        ctx.strokeStyle = "#b6c9ff";
        ctx.stroke();
        ctx.strokeStyle = "#162342";
      }
      ctx.beginPath();
      ctx.moveTo(px, py);
      ctx.lineTo(px + 2, py + 19);
      ctx.lineTo(px + 7, py + 14);
      ctx.lineTo(px + 13, py + 14);
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
      ctx.beginPath();
      ctx.roundRect(bx, by, labelWidth, 22, 6);
      ctx.fill();
      ctx.stroke();
      ctx.font = font;
      ctx.fillStyle = "#162342";
      ctx.fillText(label, bx + 8, by + 15);

      // The marker is visual only. It stays outside the page body and its form controls.
      canvas.id = "muse-client-cursor";
      canvas.setAttribute("aria-hidden", "true");
      for (const [key, value] of Object.entries({
        position: "fixed", inset: `${top}px auto auto ${left}px`, "z-index": "2147483647",
        "pointer-events": "none", width: `${width}px`, height: `${height}px`, margin: "0", border: "0",
      })) canvas.style.setProperty(key, value, "important");
      document.getElementById(canvas.id)?.remove();
      document.documentElement.append(canvas);
      const fade = canvas.animate([{ opacity: 1 }, { opacity: 1, offset: 0.8 }, { opacity: 0 }], {
        duration: 1750, fill: "forwards",
      });
      fade.onfinish = () => canvas.remove();
      setTimeout(() => canvas.remove(), 1750);
    } catch (_) {
      // A page that blocks the marker can still receive the original action.
    }
  };
  const visible = (e) => {
    if (!e || e.nodeType !== 1) return false;
    const cs = getComputedStyle(e);
    return e.getClientRects().length > 0 && cs.visibility === "visible" && cs.display !== "none";
  };
  const isDisabled = (e) => !!e.disabled || e.getAttribute("aria-disabled") === "true";
  const attrEsc = (s) => String(s).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  const idEsc = (s) => (window.CSS && CSS.escape ? CSS.escape(s) : String(s).replace(/([^\w-])/g, "\\$1"));

  const isPasswordField = (e) =>
    e instanceof HTMLInputElement && (e.type || "text").toLowerCase() === "password";
  const isEditableField = (e) => {
    if (!e || e.nodeType !== 1) return false;
    if (e instanceof HTMLTextAreaElement) return true;
    if (e instanceof HTMLInputElement) {
      const t = (e.type || "text").toLowerCase();
      return !["hidden", "file", "checkbox", "radio", "button", "submit", "reset", "image", "range", "color"].includes(t);
    }
    return !!e.isContentEditable;
  };

  const labelByIds = (e) => {
    const ids = (e.getAttribute("aria-labelledby") || "").trim().split(/\s+/).filter(Boolean);
    if (ids.length === 0) return "";
    return ids.map((id) => document.getElementById(id)?.innerText || "").join(" ");
  };

  const fieldLabel = (e) =>
    tidy(
      e.getAttribute("aria-label") ||
        labelByIds(e) ||
        e.labels?.[0]?.innerText ||
        e.placeholder ||
        e.getAttribute("title") ||
        e.name ||
        e.id,
      100,
    );

  const clickLabel = (e) =>
    tidy(
      e.getAttribute("aria-label") ||
        labelByIds(e) ||
        e.getAttribute("title") ||
        e.innerText ||
        (e instanceof HTMLInputElement ? e.value : "") ||
        e.querySelector("img[alt]")?.getAttribute("alt") ||
        e.textContent,
      120,
    );

  const describe = (e) => ({
    tag: e.tagName.toLowerCase(),
    text: isEditableField(e) ? fieldLabel(e) : clickLabel(e),
  });

  const isUnique = (sel, el) => {
    try {
      const list = document.querySelectorAll(sel);
      return list.length === 1 && list[0] === el;
    } catch (_) {
      return false;
    }
  };

  const uniqueSelector = (el) => {
    if (!el || el === document.body) return "body";
    if (el.id) {
      const s = "#" + idEsc(el.id);
      if (isUnique(s, el)) return s;
    }
    const tid = el.getAttribute("data-testid");
    if (tid) {
      const s = `${el.tagName.toLowerCase()}[data-testid="${attrEsc(tid)}"]`;
      if (isUnique(s, el)) return s;
    }
    const name = el.getAttribute("name");
    if (name && /^(input|textarea|select|button)$/i.test(el.tagName)) {
      const typeAttr = el.tagName === "INPUT" && el.type ? `[type="${attrEsc(el.type)}"]` : "";
      const s = `${el.tagName.toLowerCase()}${typeAttr}[name="${attrEsc(name)}"]`;
      if (isUnique(s, el)) return s;
    }
    const parts = [];
    let cur = el;
    for (let depth = 0; cur && cur.nodeType === 1 && cur !== document.documentElement && depth < 8; depth++) {
      if (cur !== el && cur.id) {
        const anchor = "#" + idEsc(cur.id);
        if (document.querySelectorAll(anchor).length === 1) {
          parts.unshift(anchor);
          break;
        }
      }
      const tag = cur.tagName.toLowerCase();
      let seg = tag;
      if (cur.parentElement) {
        const sibs = Array.from(cur.parentElement.children).filter((c) => c.tagName === cur.tagName);
        if (sibs.length > 1) {
          seg += `:nth-of-type(${sibs.indexOf(cur) + 1})`;
        }
      }
      parts.unshift(seg);
      const candidate = parts.join(" > ");
      if (isUnique(candidate, el)) return candidate;
      cur = cur.parentElement;
    }
    return parts.join(" > ");
  };

  const rowContext = (el, ownText) => {
    let cur = el.parentElement;
    let fallback = "";
    for (let i = 0; cur && cur !== document.body && cur !== document.documentElement && i < 8; i++) {
      if (visible(cur)) {
        const t = tidy(cur.innerText, 300);
        if (t && t.length > ownText.length + 2) {
          if (t.length <= 220) return t;
          if (!fallback) fallback = t.slice(0, 180);
        }
      }
      cur = cur.parentElement;
    }
    return fallback;
  };

  const nearAncestorLength = (el, wantLower) => {
    let cur = el;
    for (let i = 0; cur && cur !== document.body && cur !== document.documentElement && i < 12; i++) {
      const t = tidy(cur.innerText, 3000).toLowerCase();
      if (t.includes(wantLower)) return t.length;
      cur = cur.parentElement;
    }
    return Infinity;
  };

  const collectControls = (root, limit) => {
    const out = [];
    const list = Array.from(
      root.querySelectorAll(
        "button,input[type=submit],input[type=button],input[type=reset],[role=button],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch],summary",
      ),
    ).filter(visible);
    for (const el of list) {
      if (out.length >= limit) break;
      const text = clickLabel(el);
      const aria = tidy(el.getAttribute("aria-label"), 100);
      const entry = {
        index: out.length,
        tag: el.tagName.toLowerCase(),
        text,
        disabled: isDisabled(el),
        selector: uniqueSelector(el),
      };
      if (el instanceof HTMLInputElement) entry.type = (el.type || "button").toLowerCase();
      if (aria && aria !== text) entry.aria_label = aria;
      if (el.getAttribute("role")) entry.role = el.getAttribute("role");
      const checked = el.getAttribute("aria-checked");
      if (checked !== null) entry.checked = checked === "true";
      const ctx = rowContext(el, text);
      if (ctx) entry.context = ctx;
      out.push(entry);
    }
    return out;
  };

  const collectFields = (root, limit) => {
    const out = [];
    const list = Array.from(
      root.querySelectorAll('input,textarea,select,[contenteditable="true"],[contenteditable=""],[role="textbox"]'),
    ).filter((el) => {
      if (!visible(el)) return false;
      if (el instanceof HTMLInputElement && (el.type || "").toLowerCase() === "hidden") return false;
      return true;
    });
    for (const el of list) {
      if (out.length >= limit) break;
      const tag = el.tagName.toLowerCase();
      const type = el instanceof HTMLInputElement ? (el.type || "text").toLowerCase() : tag;
      const label = tidy(el.labels?.[0]?.innerText || el.getAttribute("aria-label") || labelByIds(el), 100);
      let val = "";
      if (isPasswordField(el)) {
        val = el.value ? "***" : "";
      } else if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) {
        val = el instanceof HTMLInputElement && (type === "checkbox" || type === "radio") ? String(!!el.checked) : tidy(el.value, 200);
      } else {
        val = tidy(el.innerText, 200);
      }
      const entry = {
        index: out.length,
        tag,
        type,
        name: el.getAttribute("name") || "",
        id: el.id || "",
        label,
        placeholder: tidy(el.getAttribute("placeholder"), 100),
        autocomplete: el.getAttribute("autocomplete") || "",
        value: val,
        disabled: isDisabled(el),
        required: !!el.required || el.getAttribute("aria-required") === "true",
        selector: uniqueSelector(el),
      };
      if (el.form) entry.form_selector = uniqueSelector(el.form);
      if (el instanceof HTMLSelectElement) {
        entry.options = Array.from(el.options)
          .slice(0, 50)
          .map((o) => ({ value: o.value, text: tidy(o.text, 80), selected: !!o.selected }));
      }
      out.push(entry);
    }
    return out;
  };

  if (a.op === "info") {
    return { url: location.href, title: document.title };
  }

  if (a.op === "read") {
    let root = document.body;
    if (a.selector) {
      try {
        root = document.querySelector(a.selector);
      } catch (_) {
        return { error: "invalid CSS selector" };
      }
      if (!root) return { error: "no element matches selector" };
    }
    const max = Number(a.max_chars || 20000);
    const text = root ? root.innerText : "";
    const out = {
      url: location.href,
      title: document.title,
      text: text.slice(0, max),
      truncated: text.length > max,
    };
    const scope = root || document;
    if (a.links || a.structure) {
      const seen = new Set();
      out.links = [];
      for (const l of scope.querySelectorAll("a[href]")) {
        if (out.links.length >= 200) break;
        if (!/^https?:/.test(l.href) || seen.has(l.href) || !visible(l)) continue;
        seen.add(l.href);
        out.links.push({
          text: clickLabel(l),
          href: l.href,
          selector: uniqueSelector(l),
        });
      }
    }
    if (a.controls || a.structure) {
      out.controls = collectControls(scope, 200);
    }
    if (a.forms || a.structure) {
      out.fields = collectFields(scope, 150);
    }
    if (a.html) {
      const rawHtml = root ? (a.selector ? root.outerHTML : root.innerHTML) : "";
      out.html = rawHtml.slice(0, max);
      out.html_truncated = rawHtml.length > max;
    }
    return out;
  }

  // For /wait: is the page loaded, and (if asked) have selectors/text appeared or disappeared?
  if (a.op === "probe") {
    const text = document.body ? document.body.innerText : "";
    const out = {
      url: location.href,
      title: document.title,
      ready: document.readyState === "complete",
      text_len: text.length,
      text_head: tidy(text, 120),
      text_tail: tidy(text.slice(-120), 120),
    };
    if (a.not_url && location.href === a.not_url) {
      out.url_changed = false;
    } else if (a.not_url) {
      out.url_changed = true;
    }
    let ok = true;
    if (a.selector) {
      let matches;
      try {
        matches = Array.from(document.querySelectorAll(a.selector));
      } catch (_) {
        return { error: "invalid CSS selector" };
      }
      const found = matches.some(visible) || matches.length > 0;
      out.found = found;
      if (!found) ok = false;
    }
    if (a.text_match) {
      const want = tidy(a.text_match, 500).toLowerCase();
      const hasText = text.toLowerCase().includes(want);
      out.found = out.found === false ? false : hasText;
      if (!hasText) ok = false;
    }
    if (a.gone_selector) {
      let goneMatches;
      try {
        goneMatches = Array.from(document.querySelectorAll(a.gone_selector));
      } catch (_) {
        return { error: "invalid gone_selector CSS selector" };
      }
      const stillVisible = goneMatches.some(visible);
      out.gone = !stillVisible;
      if (stillVisible) ok = false;
    }
    if (a.gone_text) {
      const wantGone = tidy(a.gone_text, 500).toLowerCase();
      const stillThere = text.toLowerCase().includes(wantGone);
      out.gone = out.gone === false ? false : !stillThere;
      if (stillThere) ok = false;
    }
    out.satisfied = ok;
    return out;
  }

  if (a.op === "scroll") {
    // App-like pages, the light chat among them, scroll a panel while the
    // document itself stays put.
    let panel = null;
    if (document.documentElement.scrollHeight <= innerHeight + 1) {
      let area = 0;
      for (const el of document.querySelectorAll("body, body *")) {
        if (el.scrollHeight <= el.clientHeight + 1 || el.clientHeight * el.clientWidth <= area) continue;
        if (!/auto|scroll/.test(getComputedStyle(el).overflowY)) continue;
        panel = el;
        area = el.clientHeight * el.clientWidth;
      }
    }
    if (panel) {
      if (a.to === "top") panel.scrollTop = 0;
      else if (a.to === "bottom") panel.scrollTop = panel.scrollHeight;
      else panel.scrollTop += a.pixels === null ? Math.round(panel.clientHeight * 0.8) * (a.up ? -1 : 1) : a.pixels;
      showCursor(panel, "Scroll");
      return { scroll_y: Math.round(panel.scrollTop), scroll_height: panel.scrollHeight };
    }
    if (a.to === "top") scrollTo(0, 0);
    else if (a.to === "bottom") scrollTo(0, document.documentElement.scrollHeight);
    else scrollBy(0, a.pixels === null ? Math.round(innerHeight * 0.8) * (a.up ? -1 : 1) : a.pixels);
    showCursor(document.documentElement, "Scroll");
    return { scroll_y: Math.round(scrollY), scroll_height: document.documentElement.scrollHeight };
  }

  // Resolve an element for click / type / select / key, with within, near_text, and index support.
  const find = (mode) => {
    let roots = [document];
    if (a.within) {
      let containers;
      try {
        containers = Array.from(document.querySelectorAll(a.within)).filter(visible);
      } catch (_) {
        return { error: "invalid \"within\" CSS selector" };
      }
      if (containers.length === 0) return { error: "no visible container matches \"within\" selector" };
      roots = containers;
    }

    const unwrapEditable = (el) => {
      if (isEditableField(el)) return el;
      if (el instanceof HTMLLabelElement && el.control && visible(el.control) && isEditableField(el.control)) {
        return el.control;
      }
      const inner = el.querySelector?.(
        'input:not([type="hidden"]):not([type="file"]):not([type="checkbox"]):not([type="radio"]):not([type="submit"]):not([type="button"]),textarea,[contenteditable="true"],[contenteditable=""]',
      );
      return inner && visible(inner) ? inner : el;
    };

    const dedup = (arr) => Array.from(new Set(arr));
    const fieldKeys = (e) =>
      [
        e.getAttribute("aria-label"),
        labelByIds(e),
        e.labels?.[0]?.innerText,
        e.getAttribute("placeholder"),
        e.getAttribute("title"),
        e.getAttribute("name"),
        e.id,
      ]
        .map((v) => tidy(v, 200).toLowerCase())
        .filter(Boolean);
    const rankMatches = (list, keyListFn, want) => {
      const exact = list.filter((e) => keyListFn(e).some((k) => k === want));
      const partial = list.filter((e) => !exact.includes(e) && keyListFn(e).some((k) => k.includes(want)));
      return [...exact, ...partial];
    };
    const CLICKABLE_SEL =
      "a,button,input[type=submit],input[type=button],input[type=reset],[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch],summary,label";
    const FIELD_SEL = 'input,textarea,select,[contenteditable="true"],[contenteditable=""],[role="textbox"]';
    const qAll = (sel) => dedup(roots.flatMap((r) => Array.from(r.querySelectorAll(sel))));
    let candidates = [];

    if (a.selector) {
      let raw = [];
      for (const r of roots) {
        try {
          raw.push(...r.querySelectorAll(a.selector));
        } catch (_) {
          return { error: "invalid CSS selector" };
        }
      }
      raw = dedup(raw);
      if (raw.length === 0) return { error: "no element matches selector" };
      let vis = raw.filter(visible);
      if (mode === "type") {
        // Handle selectors pointing at <label> or styled wrapper around an input.
        vis = raw.map(unwrapEditable).filter(visible);
      }
      if (vis.length === 0) return { error: "matching element is not visible" };
      candidates = vis;
    } else if (a.text_match) {
      const want = tidy(a.text_match, 500).toLowerCase();
      if (mode === "type") {
        const all = qAll(FIELD_SEL).filter((e) => visible(e) && isEditableField(e));
        candidates = rankMatches(all, fieldKeys, want);
        if (candidates.length === 0) return { error: "no visible input matches that label or placeholder" };
      } else if (mode === "select") {
        const all = qAll("select").filter(visible);
        candidates = rankMatches(all, fieldKeys, want);
        if (candidates.length === 0) return { error: "no visible select element matches that label" };
      } else if (mode === "key") {
        const all = dedup([...qAll(FIELD_SEL), ...qAll(CLICKABLE_SEL)]).filter(visible);
        candidates = rankMatches(all, (e) => [...fieldKeys(e), clickLabel(e).toLowerCase()].filter(Boolean), want);
        if (candidates.length === 0) return { error: "no visible element matches that label or text" };
      } else {
        const all = qAll(CLICKABLE_SEL).filter(visible);
        candidates = rankMatches(all, (e) => [clickLabel(e).toLowerCase()].filter(Boolean), want);
        if (candidates.length === 0) return { error: "no visible clickable element with that text" };
      }
    } else {
      const e = document.activeElement;
      if (!e || e === document.body || e === document.documentElement) {
        return { error: "no focused element; give a selector or text" };
      }
      candidates = [e];
    }

    if (a.near_text) {
      const near = tidy(a.near_text, 500).toLowerCase();
      const scored = candidates
        .map((el) => ({ el, len: nearAncestorLength(el, near) }))
        .filter((item) => Number.isFinite(item.len));
      if (scored.length === 0) return { error: "no matching element near that text" };
      scored.sort((x, y) => x.len - y.len);
      // Keep candidates sharing the tightest container size range (or sort by closeness).
      candidates = scored.map((item) => item.el);
    }

    const idx = a.index === undefined || a.index === null ? 0 : Number(a.index);
    if (!Number.isInteger(idx) || idx < 0) return { error: "index must be a non-negative integer" };
    if (idx >= candidates.length) {
      return { error: `match index ${idx} out of range (${candidates.length} match${candidates.length === 1 ? "" : "es"})` };
    }
    return { e: candidates[idx], match_count: candidates.length };
  };

  const submitFormOrEnter = (e) => {
    const opts = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
    const go = e.dispatchEvent(new KeyboardEvent("keydown", opts));
    e.dispatchEvent(new KeyboardEvent("keypress", opts));
    e.dispatchEvent(new KeyboardEvent("keyup", opts));
    if (go && e.form) {
      if (typeof e.form.requestSubmit === "function") {
        try {
          e.form.requestSubmit();
          return;
        } catch (_) {}
      }
      const btn = e.form.querySelector('button[type="submit"], input[type="submit"], button:not([type])');
      if (btn && visible(btn) && !isDisabled(btn)) btn.click();
      else e.form.submit();
    }
  };

  if (a.op === "click") {
    const r = find("click");
    if (r.error) return r;
    if (!visible(r.e) || r.e.matches('input[type="file"], a[download]')) {
      return { error: "cannot click this element" };
    }
    if (isDisabled(r.e)) {
      return { error: "element is disabled" };
    }
    // keep_page (the chat tab): never follow a link off this page; hand
    // its URL back so the app opens it in a new tab instead.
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
    r.e.scrollIntoView({ block: "center", behavior: "instant" });
    r.e.focus?.();
    const clicked = describe(r.e);
    const selector = uniqueSelector(r.e);
    showCursor(r.e, "Click");
    r.e.click();
    return { clicked, selector, matches: r.match_count };
  }

  if (a.op === "type") {
    const r = find("type");
    if (r.error) return r;
    const e = r.e;
    if (!visible(e) || !isEditableField(e)) {
      return { error: "target is not a visible text field or contenteditable" };
    }
    if (isDisabled(e) || e.readOnly) {
      return { error: "field is disabled or read-only" };
    }
    e.scrollIntoView({ block: "center", behavior: "instant" });
    e.focus();
    showCursor(e, "Type");
    const text = String(a.text ?? "");
    if (e instanceof HTMLInputElement || e instanceof HTMLTextAreaElement) {
      const proto = e instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      const value = a.append ? e.value + text : text;
      const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
      if (setter) setter.call(e, value);
      else e.value = value;
      try {
        e.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: text }));
      } catch (_) {
        e.dispatchEvent(new Event("input", { bubbles: true }));
      }
      e.dispatchEvent(new Event("change", { bubbles: true }));
    } else if (e.isContentEditable) {
      if (!a.append) document.execCommand("selectAll", false);
      const inserted = document.execCommand("insertText", false, text);
      if (!inserted) {
        e.textContent = a.append ? (e.textContent || "") + text : text;
        e.dispatchEvent(new Event("input", { bubbles: true }));
      }
    } else {
      return { error: "target is not a text field or contenteditable" };
    }
    if (a.submit) {
      submitFormOrEnter(e);
    }
    return { typed: describe(e), selector: uniqueSelector(e), submitted: !!a.submit };
  }

  if (a.op === "select") {
    const r = find("select");
    if (r.error) return r;
    const e = r.e;
    if (!(e instanceof HTMLSelectElement) || !visible(e)) {
      return { error: "target is not a visible select dropdown" };
    }
    if (isDisabled(e)) return { error: "select element is disabled" };
    const opts = Array.from(e.options);
    let picked = null;
    if (a.value !== undefined && a.value !== null) {
      picked = opts.find((o) => o.value === String(a.value));
    } else if (a.option !== undefined && a.option !== null) {
      const want = tidy(a.option, 200).toLowerCase();
      picked =
        opts.find((o) => tidy(o.text, 200).toLowerCase() === want) ||
        opts.find((o) => tidy(o.text, 200).toLowerCase().includes(want));
    } else if (a.option_index !== undefined && a.option_index !== null) {
      picked = opts[Number(a.option_index)] || null;
    }
    if (!picked) return { error: "no matching option in select element" };
    e.scrollIntoView({ block: "center", behavior: "instant" });
    e.focus();
    showCursor(e, "Select");
    e.value = picked.value;
    picked.selected = true;
    e.dispatchEvent(new Event("input", { bubbles: true }));
    e.dispatchEvent(new Event("change", { bubbles: true }));
    return {
      selected: { tag: "select", name: e.name || "", value: e.value, text: tidy(picked.text, 100) },
      selector: uniqueSelector(e),
    };
  }

  if (a.op === "key") {
    let e = document.activeElement || document.body;
    if (a.selector || a.text_match) {
      const r = find("key");
      if (r.error) return r;
      e = r.e;
      e.focus?.();
    }
    let shift = !!a.shift;
    let ctrl = !!a.ctrl;
    let alt = !!a.alt;
    let meta = !!a.meta;
    let rawKey = String(a.key || "").trim();
    while (/^(shift|ctrl|control|alt|option|meta|cmd|command)\+/i.test(rawKey)) {
      const m = rawKey.match(/^([a-z]+)\+(.*)$/i);
      const mod = m[1].toLowerCase();
      if (mod === "shift") shift = true;
      else if (mod === "ctrl" || mod === "control") ctrl = true;
      else if (mod === "alt" || mod === "option") alt = true;
      else meta = true;
      rawKey = m[2].trim();
    }
    const keyMap = {
      tab: { key: "Tab", code: "Tab", keyCode: 9 },
      enter: { key: "Enter", code: "Enter", keyCode: 13 },
      return: { key: "Enter", code: "Enter", keyCode: 13 },
      esc: { key: "Escape", code: "Escape", keyCode: 27 },
      escape: { key: "Escape", code: "Escape", keyCode: 27 },
      space: { key: " ", code: "Space", keyCode: 32 },
      " ": { key: " ", code: "Space", keyCode: 32 },
      backspace: { key: "Backspace", code: "Backspace", keyCode: 8 },
      delete: { key: "Delete", code: "Delete", keyCode: 46 },
      arrowdown: { key: "ArrowDown", code: "ArrowDown", keyCode: 40 },
      down: { key: "ArrowDown", code: "ArrowDown", keyCode: 40 },
      arrowup: { key: "ArrowUp", code: "ArrowUp", keyCode: 38 },
      up: { key: "ArrowUp", code: "ArrowUp", keyCode: 38 },
      arrowleft: { key: "ArrowLeft", code: "ArrowLeft", keyCode: 37 },
      left: { key: "ArrowLeft", code: "ArrowLeft", keyCode: 37 },
      arrowright: { key: "ArrowRight", code: "ArrowRight", keyCode: 39 },
      right: { key: "ArrowRight", code: "ArrowRight", keyCode: 39 },
      home: { key: "Home", code: "Home", keyCode: 36 },
      end: { key: "End", code: "End", keyCode: 35 },
      pageup: { key: "PageUp", code: "PageUp", keyCode: 33 },
      pagedown: { key: "PageDown", code: "PageDown", keyCode: 34 },
    };
    const spec = keyMap[rawKey.toLowerCase()] || {
      key: rawKey,
      code: rawKey.length === 1 ? (/^[a-z]$/i.test(rawKey) ? "Key" + rawKey.toUpperCase() : rawKey) : rawKey,
      keyCode: rawKey.length === 1 ? rawKey.toUpperCase().charCodeAt(0) : 0,
    };
    const opts = {
      key: spec.key,
      code: spec.code,
      keyCode: spec.keyCode,
      which: spec.keyCode,
      shiftKey: shift,
      ctrlKey: ctrl,
      altKey: alt,
      metaKey: meta,
      bubbles: true,
      cancelable: true,
    };
    if (e !== document.body) showCursor(e, "Key press");
    const go = e.dispatchEvent(new KeyboardEvent("keydown", opts));
    if (spec.key === "Enter" || spec.key.length === 1) {
      e.dispatchEvent(new KeyboardEvent("keypress", opts));
    }
    e.dispatchEvent(new KeyboardEvent("keyup", opts));

    let focused = null;
    if (go && spec.key === "Tab" && !opts.ctrlKey && !opts.altKey && !opts.metaKey) {
      const tabbables = Array.from(
        document.querySelectorAll(
          'a[href],button:not([disabled]),input:not([disabled]):not([type="hidden"]),select:not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex="-1"]),[contenteditable="true"],[contenteditable=""]',
        ),
      ).filter(visible);
      if (tabbables.length > 0) {
        const curIdx = tabbables.indexOf(document.activeElement);
        let nextIdx;
        if (curIdx === -1) nextIdx = opts.shiftKey ? tabbables.length - 1 : 0;
        else nextIdx = (curIdx + (opts.shiftKey ? -1 : 1) + tabbables.length) % tabbables.length;
        const nextEl = tabbables[nextIdx];
        nextEl.scrollIntoView({ block: "nearest", behavior: "instant" });
        nextEl.focus();
        showCursor(nextEl, "Focus");
        focused = { ...describe(nextEl), selector: uniqueSelector(nextEl) };
      }
    } else if (go && spec.key === "Enter" && e !== document.body) {
      if (e.matches('button, a[href], [role="button"], input[type="submit"], input[type="button"], summary')) {
        if (!isDisabled(e)) e.click();
      } else if (e.form) {
        if (typeof e.form.requestSubmit === "function") {
          try {
            e.form.requestSubmit();
          } catch (_) {}
        } else {
          e.form.submit();
        }
      }
    } else if (go && spec.key === " " && e !== document.body) {
      if (e.matches('input[type="checkbox"], input[type="radio"], button, [role="button"], [role="checkbox"], [role="radio"], [role="switch"]')) {
        if (!isDisabled(e)) e.click();
      }
    }
    return { pressed: spec.key, target: describe(e), focused };
  }

  // ---- Saved workflows (src/workflows) ----

  const CLICKS =
    "a,button,input[type=submit],input[type=button],input[type=reset],input[type=checkbox],input[type=radio],[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch],summary,label";
  const FIELDS = 'input,textarea,select,[contenteditable="true"],[contenteditable=""],[role="textbox"]';

  // What an element looks like, to find it again when the page has changed
  // (workflows/model.rs Target).
  const portrait = (e) => {
    const field = isEditableField(e) || e instanceof HTMLSelectElement;
    const text = field ? fieldLabel(e) : tidy(clickLabel(e) || e.labels?.[0]?.innerText, 120);
    return {
      selector: uniqueSelector(e),
      text,
      tag: e.tagName.toLowerCase(),
      role: e.getAttribute("role") || "",
      name: e.getAttribute("name") || "",
      test_id: e.getAttribute("data-testid") || "",
      href: e instanceof HTMLAnchorElement && /^https?:/.test(e.href) ? e.href.slice(0, 300) : "",
      near: rowContext(e, text).slice(0, 120),
    };
  };

  // For finding a recorded element: what its selector hits now, and
  // everything of the same sort on the page.
  if (a.op === "locate") {
    const mode = a.mode;
    const fits = (e) =>
      visible(e) && !e.closest("#muse-client-veil") &&
      (mode === "type" ? isEditableField(e) : mode === "select" ? e instanceof HTMLSelectElement : true);
    let at = null;
    if (a.selector) {
      try {
        at = Array.from(document.querySelectorAll(a.selector)).find(fits) || null;
      } catch (_) {
        return { error: "invalid CSS selector" };
      }
    }
    const wanted = mode === "type" ? FIELDS : mode === "select" ? "select" : mode === "read" ? "main,article,section,[role=main],table,ul,ol,h1,h2,h3,[id]" : CLICKS;
    const others = Array.from(document.querySelectorAll(wanted)).filter(fits).slice(0, 400).map(portrait);
    return { at: at && portrait(at), others };
  }

  // Is there still a sign-in to do here? Looks only at which fields exist.
  if (a.op === "signin") {
    const fields = Array.from(document.querySelectorAll("input")).filter(visible);
    const asks = (e) => isPasswordField(e) || /current-password|one-time-code|username/.test(e.autocomplete || "");
    const place = /(^|[/.])(login|signin|sign-in|sign_in|accounts|auth|sso)([/.?]|$)/i.test(location.hostname + location.pathname);
    const named = place && fields.some((e) => /^(email|text|tel)$/.test(e.type) && /user|mail|login|phone|identifier/i.test(`${e.name} ${e.id} ${e.placeholder}`));
    const text = document.body ? document.body.innerText.toLowerCase() : "";
    return {
      url: location.href,
      ready: document.readyState === "complete" && text.trim().length > 0,
      form: fields.some(asks) || named,
      found: !a.text_match || text.includes(tidy(a.text_match, 500).toLowerCase()),
    };
  }

  // Note what the user does here, and hand over what was noted since the last
  // look. Passwords, card numbers and codes are never read: only that there
  // was one. The notes wait in sessionStorage so a page change keeps them.
  if (a.op === "record") {
    const KEY = "muse-client-tape";
    const load = () => {
      try {
        return JSON.parse(sessionStorage.getItem(KEY) || "[]");
      } catch (_) {
        return [];
      }
    };
    const store = (list) => {
      try {
        if (list.length) sessionStorage.setItem(KEY, JSON.stringify(list));
        else sessionStorage.removeItem(KEY);
      } catch (_) {
        // A page without storage: what is noted between looks may be lost.
      }
    };
    if (a.stop) {
      const rest = load();
      store([]);
      window.__museTape?.();
      return { events: rest, url: location.href };
    }
    if (!window.__museTape) {
      const note = (kind, e, value) => {
        const list = load();
        const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
        list.push({ id, kind, target: kind === "secret" ? {} : portrait(e), value: value || "", url: location.href, at: Date.now() });
        store(list.slice(-200));
      };
      const secret = (e) => {
        const words = `${e.autocomplete || ""} ${e.name || ""} ${e.id || ""} ${fieldLabel(e)}`;
        return isPasswordField(e) || /password|passcode|one-time|otp|\bcc-|card.?number|cvv|cvc|security code|\bpin\b/i.test(words);
      };
      const typed = new Map();
      const flush = (e) => {
        if (!typed.has(e)) return;
        typed.delete(e);
        if (!secret(e)) note("type", e, "value" in e ? e.value : e.innerText);
      };
      let entered = 0;
      let labelled = null;
      const on = {
        input: (ev) => {
          const e = ev.target;
          if (!ev.isTrusted || !isEditableField(e)) return;
          if (secret(e)) {
            if (!typed.has(e)) note("secret", e);
            typed.set(e, true);
            return;
          }
          typed.set(e, true);
        },
        change: (ev) => {
          const e = ev.target;
          if (!ev.isTrusted) return;
          if (e instanceof HTMLSelectElement) note("select", e, tidy(e.options[e.selectedIndex]?.text, 200));
          else flush(e);
        },
        focusout: (ev) => flush(ev.target),
        keydown: (ev) => {
          const e = ev.target;
          if (!ev.isTrusted || ev.key !== "Enter" || ev.isComposing || !isEditableField(e)) return;
          if ((e instanceof HTMLTextAreaElement || e.isContentEditable) && !ev.ctrlKey && !ev.metaKey) return;
          flush(e);
          entered = Date.now();
          if (!secret(e)) note("enter", e);
        },
        click: (ev) => {
          if (!ev.isTrusted) return;
          for (const e of Array.from(typed.keys())) flush(e);
          // Enter in a form also "clicks" its button.
          if (ev.detail === 0 && Date.now() - entered < 400) return;
          const from = ev.target instanceof Element ? ev.target : ev.target?.parentElement;
          let e = from?.closest(CLICKS);
          for (let up = from, i = 0; !e && up && up !== document.body && i < 5; up = up.parentElement, i++) {
            if (getComputedStyle(up).cursor === "pointer") e = up;
          }
          if (!e || isEditableField(e) || e instanceof HTMLSelectElement) return;
          if (e instanceof HTMLLabelElement) {
            if (e.control && (isEditableField(e.control) || e.control instanceof HTMLSelectElement)) return;
            labelled = e.control;
          } else if (e === labelled) {
            labelled = null;
            return;
          }
          note("click", e);
        },
        // Storage stays behind when a link leaves the site: hold the link
        // until what was noted has been read.
        leave: (ev) => {
          if (!ev.isTrusted || ev.defaultPrevented || ev.button !== 0 || ev.ctrlKey || ev.metaKey || ev.shiftKey) return;
          const link = ev.target instanceof Element && ev.target.closest("a[href]");
          if (!link || (link.target && link.target !== "_self") || !/^https?:/.test(link.href) || link.origin === location.origin) return;
          ev.preventDefault();
          setTimeout(() => location.assign(link.href), 450);
        },
      };
      for (const kind of ["input", "change", "focusout", "keydown", "click"]) window.addEventListener(kind, on[kind], true);
      window.addEventListener("click", on.leave, false);
      window.__museTape = () => {
        for (const kind of ["input", "change", "focusout", "keydown", "click"]) window.removeEventListener(kind, on[kind], true);
        window.removeEventListener("click", on.leave, false);
        delete window.__museTape;
      };
    }
    const events = load();
    store([]);
    // What is selected, for "Keep this text".
    let selection = null;
    const picked = getSelection();
    if (picked && !picked.isCollapsed && picked.rangeCount) {
      const box = picked.getRangeAt(0).commonAncestorContainer;
      const e = box instanceof Element ? box : box.parentElement;
      if (e && e !== document.body && e !== document.documentElement) selection = { ...portrait(e), text: "" };
    }
    return { events, selection, url: location.href, title: document.title };
  }

  return { error: "unknown op" };
}
