// Runs in the meeting page once a second: moves one step towards the call as a
// silent listener (mic & camera always off) and reports where it is.
((want) => {
  const seen = (e) => !!e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden";
  const all = (q) => [...document.querySelectorAll(q)].filter(seen);
  const words = (e) => (e.innerText || "").trim();
  const label = (e) => e.getAttribute("aria-label") || "";
  const button = (re) => all("button, [role=button]").find((b) => re.test(words(b)) || re.test(label(b)));
  const text = document.body ? document.body.innerText : "";
  const at = (where, note = "") => JSON.stringify({ at: where, note, title: (document.title || "").replace(/^Meet\s*[-–:]?\s*/, "").trim() });

  const kept = (window.__museGuest ??= {});

  // Silent listener: both microphone and camera stay off at all times.
  const muteAll = () => {
    for (const el of all("[data-is-muted=false]")) {
      if (/^turn (on|off) (microphone|camera)/i.test(label(el))) el.click();
    }
  };

  if (/(^|\.)accounts\.google\.com$/.test(location.hostname)) return at("signin");
  const leave = button(/^leave call$/i);
  if (leave) {
    if (want.leave) {
      leave.click();
      return at("over");
    }
    muteAll();
    const tip = button(/^(got it|dismiss|close)$/i);
    if (tip) tip.click();
    return at("in");
  }

  // Dismiss lobby popups ("Continue without microphone and camera", "Got it", etc.)
  const dismiss = button(/^(continue without (microphone|mic)( and camera)?|use without an account|continue as guest|dismiss|got it|not now)$/i);
  if (dismiss) {
    dismiss.click();
    return at("lobby");
  }

  // Some of these are written with a curly apostrophe.
  const plain = text.replace(/\u2019/g, "'");
  const gone = plain.match(
    /^(you left the (meeting|video call)|you've been removed from the meeting|one of the participants removed you|you joined this meeting in another window|your host ended the meeting|this meeting has gone on longer|you exited the call|(the|this) (video )?(call|meeting) (has )?(already )?ended).*$/im,
  );
  if (gone) return at("over", gone[0]);
  const refused = plain.match(
    /^(you (can't|cannot|aren't allowed to|weren't able to) join|you're not allowed to join|can't join the video call|someone in the call denied your request|no one responded to your request|the meeting code you entered|check your meeting code|your meeting code has expired|invalid video call name|this meeting (is full|hasn't started)|this call has reached the maximum|this video call (is restricted|isn't available)|the host's organization policy|there('s| is| was) a problem (joining|connecting)|it's taking too long to connect|the call was declined|couldn't start the video call|this call could not be started).*$/im,
  );
  if (refused) return at("refused", refused[0]);

  const name = all("input[type=text]").find((i) => /your name/i.test(label(i) + i.placeholder));
  if (name && name.value !== want.name) {
    name.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(name, want.name);
    name.dispatchEvent(new Event("input", { bubbles: true }));
    return at("lobby");
  }
  muteAll();
  const join = button(/^(ask to join|join now|join anyway|join the call now|join the waiting room|join as a viewer)/i);
  if (join) {
    if (!join.disabled && join.getAttribute("aria-disabled") !== "true") {
      join.click();
      kept.asked = true;
    }
    return at("lobby");
  }
  return at(kept.asked ? "waiting" : "lobby");
})
