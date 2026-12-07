// Read-only status extractor for https://muse.ai chat webviews.
// Returns { working: boolean, muse_name: string | null } or { skip: true }.
() => {
  if (location.protocol !== "https:" || !/(?:^|\.)muse\.ai$/i.test(location.hostname)) {
    return { skip: true };
  }

  const tidy = (s, n) => String(s || "").replace(/\s+/g, " ").trim().slice(0, n || 120);
  const visible = (e) => {
    if (!e) return false;
    const cs = getComputedStyle(e);
    return e.getClientRects().length > 0 && cs.visibility !== "hidden" && cs.display !== "none";
  };
  const isLanding = (e) =>
    !!e.closest('[class*="landing"], [data-testid="native-auth-access-pane"]');

  const badNames = /^(?:it|this|that|what|who|how|why|something|anything|nothing|not|isn't|aren't|agent|the agent|assistant|user|you)$/i;
  const cleanName = (raw) => {
    const s = tidy(raw, 48).replace(/[.,:;!?…]+$/, "").trim();
    if (!s || s.length > 40 || badNames.test(s)) return null;
    if (/\b(?:isn't|not|something)\b/i.test(s)) return null;
    return s;
  };

  let museName = null;
  const pickName = (raw) => {
    if (museName) return;
    const n = cleanName(raw);
    if (n) museName = n;
  };

  // 1. Extract Muse / assistant name from composer labels, status text, or greeting.
  for (const el of document.querySelectorAll('textarea, input, [contenteditable="true"]')) {
    if (!visible(el) || isLanding(el)) continue;
    const hint = tidy(el.getAttribute("placeholder") || el.getAttribute("aria-label"), 80);
    const m =
      hint.match(/^send message to\s+(.+)$/i) ||
      hint.match(/^message\s+(.+)$/i) ||
      hint.match(/^chat with\s+(.+)$/i) ||
      hint.match(/^ask\s+(.+?)(?:\s+anything)?$/i);
    if (m) pickName(m[1]);
  }

  let working = false;

  // 2. Active Stop / End call / Cancel generation buttons.
  for (const b of document.querySelectorAll('button, [role="button"]')) {
    if (!visible(b) || isLanding(b)) continue;
    if (b.disabled || b.getAttribute("aria-disabled") === "true") continue;
    const testId = b.getAttribute("data-testid") || "";
    if (/^(?:stop|cancel)[-_]?(?:generating|response|stream|streaming|task|message|recording)$/i.test(testId)) {
      working = true;
      break;
    }
    const label = tidy(b.getAttribute("aria-label") || b.getAttribute("title") || b.innerText, 80);
    if (
      /^stop(?:\s+(?:generating|response|responding|streaming|task|recording|dictation|call|this task|this call))?$/i.test(label) ||
      /^stop\s+task:/i.test(label) ||
      /^cancel\s+(?:generating|response|recording|call)$/i.test(label) ||
      /^end\s+call$/i.test(label)
    ) {
      working = true;
      break;
    }
    const chatLink = label.match(/^open full chat with\s+(.+)$/i);
    if (chatLink) pickName(chatLink[1]);
  }

  // 3. Working avatar video variants (e.g. *-working.mp4, *-making_something.mp4).
  if (!working) {
    for (const v of document.querySelectorAll("video")) {
      if (!visible(v) || isLanding(v)) continue;
      const src = v.currentSrc || v.src || v.querySelector("source")?.src || "";
      if (/[-_/](?:working|making_something|waiting_for_subagents)\.(?:mp4|webm|mov)(?:$|[?#])/i.test(src)) {
        working = true;
        break;
      }
    }
  }

  // 4. Explicit streaming / status data attributes.
  if (!working) {
    for (const el of document.querySelectorAll('[data-streaming="true"], [data-is-streaming="true"], [data-status], [data-state]')) {
      if (!visible(el) || isLanding(el)) continue;
      const ds = (el.getAttribute("data-status") || el.getAttribute("data-state") || "").toLowerCase();
      if (
        el.getAttribute("data-streaming") === "true" ||
        el.getAttribute("data-is-streaming") === "true" ||
        ["working", "streaming", "generating", "making_something", "waiting_for_subagents", "in_progress", "running"].includes(ds)
      ) {
        working = true;
        break;
      }
    }
  }

  // 5. Status pills, aria-live regions, and header/footer status labels.
  const statusRe = /^(?:working|making something|generating|thinking|assistant is typing|listening for dictation|starting dictation|finishing dictation|sending dictation)(?:\.{3}|…)?$/i;
  const strictStatusRe = /^(?:working|making something|generating|thinking|assistant is typing|in progress|running|running command|running device command|queued|starting|connecting|listening|listening for dictation|starting dictation|finishing dictation|sending dictation|sending)(?:\.{3}|…)?$/i;

  const inspectStatusText = (raw, isStatusNode) => {
    const s = tidy(raw, 80);
    if (!s || s.length > 64) return;
    const namedWorking = s.match(/^(.+?)\s+is\s+working(?:\.{3}|…)?$/i);
    if (namedWorking) {
      const n = cleanName(namedWorking[1]);
      if (n) {
        pickName(n);
        working = true;
      }
      return;
    }
    const namedIdle = s.match(/^(.+?)\s+is\s+idle(?:\.{3}|…)?$/i);
    if (namedIdle) {
      pickName(namedIdle[1]);
      return;
    }
    if (isStatusNode ? strictStatusRe.test(s) : statusRe.test(s)) {
      working = true;
    }
  };

  for (const el of document.querySelectorAll(
    '[role="status"], [aria-live], [data-testid*="status"], [data-testid*="working"], [aria-label*="working" i], header span, header div, footer span, footer div, form span, [data-testid*="avatar"] span, [data-testid*="avatar"] div'
  )) {
    if (!visible(el) || isLanding(el)) continue;
    if (el.closest("pre, code, blockquote, textarea, input")) continue;
    const isStatusNode = !!el.closest('[role="status"], [aria-live], [data-testid*="status"], [data-testid*="working"]');
    const aria = el.getAttribute("aria-label");
    if (aria) inspectStatusText(aria, isStatusNode);
    if (el.children.length === 0 || isStatusNode) {
      inspectStatusText(el.innerText, isStatusNode);
    }
  }

  // 6. Active aria-busy inside chat/composer (excluding initial loading skeletons).
  if (!working) {
    for (const el of document.querySelectorAll('[aria-busy="true"]')) {
      if (!visible(el) || isLanding(el)) continue;
      const aria = tidy(el.getAttribute("aria-label") || "", 80);
      if (/^loading\b/i.test(aria)) continue;
      if (el.closest('form, [data-testid*="composer"], [data-testid*="chat"], [data-testid*="message"]')) {
        working = true;
        break;
      }
    }
  }

  // 7. Greeting, avatar alt, and title fallbacks for Muse name if not yet found.
  if (!museName) {
    for (const el of document.querySelectorAll("main p, main h1, main h2, main span")) {
      if (!visible(el) || isLanding(el)) continue;
      const t = tidy(el.innerText, 80);
      const gm = t.match(/^hi,\s*i['’]m\s+([^.!?\n]{1,40})[.!]/i);
      if (gm) {
        pickName(gm[1]);
        if (museName) break;
      }
    }
  }
  if (!museName) {
    for (const el of document.querySelectorAll('img[alt*="avatar" i], video[aria-label*="avatar" i]')) {
      if (!visible(el) || isLanding(el)) continue;
      const alt = tidy(el.getAttribute("alt") || el.getAttribute("aria-label"), 80);
      const am = alt.match(/^([^,]+),\s+.+?\s+avatar$/i);
      if (am) {
        pickName(am[1]);
        if (museName) break;
      }
    }
  }
  if (!museName) {
    const tm = tidy(document.title, 80).match(/^(?:chat with\s+)?(.+?)\s+[·|\-–—]\s+muse$/i);
    if (tm) pickName(tm[1]);
  }

  // 8. A permission question: a yes button beside a no button.
  const yesRe = /^(?:allow(?: once| always| this time| for this chat| all)?|always allow|approve|accept|authori[sz]e|grant(?: access)?|confirm|yes,? (?:allow|approve|continue|proceed|do it))$/i;
  const noRe = /^(?:deny|don.t allow|do not allow|reject|decline|cancel|not now|no(?:,? thanks)?|block|skip|dismiss)$/i;
  const labelOf = (b) => tidy(b.innerText || b.getAttribute("aria-label"), 40);
  const usable = (b) =>
    visible(b) && !isLanding(b) && !b.disabled && b.getAttribute("aria-disabled") !== "true";
  let approval = null;
  const buttons = Array.from(document.querySelectorAll('button, [role="button"]')).filter(usable);
  for (let i = buttons.length - 1; i >= 0 && !approval; i--) {
    if (!yesRe.test(labelOf(buttons[i]))) continue;
    let box = buttons[i].parentElement;
    for (let up = 0; box && box !== document.body && up < 6; up++, box = box.parentElement) {
      const no = Array.from(box.querySelectorAll('button, [role="button"]')).some(
        (b) => usable(b) && noRe.test(labelOf(b)),
      );
      if (!no) continue;
      // Leave out the buttons' own words, so only the question remains.
      let text = tidy(box.innerText, 600);
      for (const b of box.querySelectorAll('button, [role="button"]')) {
        const word = labelOf(b);
        if (word) text = tidy(text.replace(word, " "), 600);
      }
      if (/\bcookies?\b/i.test(text)) break;
      if (text.length < 8) continue;
      approval = text.slice(0, 240);
      break;
    }
  }

  return { working, muse_name: museName, approval };
}
