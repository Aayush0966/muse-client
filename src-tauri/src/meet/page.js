// Runs in the meeting page once a second: moves one step towards the call and
// says where it is. It presses only what a guest would press. The page is
// opened in English (hl=en), and the words below are those in Meet's scripts.
((want) => {
  const seen = (e) => !!e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden";
  const all = (q) => [...document.querySelectorAll(q)].filter(seen);
  const words = (e) => (e.innerText || "").trim();
  const label = (e) => e.getAttribute("aria-label") || "";
  const button = (re) => all("button, [role=button]").find((b) => re.test(words(b)) || re.test(label(b)));
  const text = document.body ? document.body.innerText : "";
  let muted = false;
  const at = (where, note = "") => JSON.stringify({ at: where, note, muted, title: (document.title || "").replace(/^Meet\s*[-–:]?\s*/, "").trim() });

  const kept = (window.__museGuest ??= {});

  // The microphone follows the Talk switch, and the camera stays off. Each
  // change of the switch is passed on once: when a host mutes Muse, it stays
  // muted until the user turns Talk off and on.
  const devices = () => {
    const mic = all("[data-is-muted]").find((b) => /^turn (on|off) microphone/i.test(label(b)));
    if (mic) {
      const on = mic.dataset.isMuted !== "true";
      if (on === want.talk) kept.talk = want.talk;
      else if (kept.talk !== want.talk || on) mic.click();
      else muted = true;
    }
    const camera = all("[data-is-muted=false]").find((b) => /^turn (on|off) camera/i.test(label(b)));
    if (camera) camera.click();
  };

  if (/(^|\.)accounts\.google\.com$/.test(location.hostname)) return at("signin");
  const leave = button(/^leave call$/i);
  if (leave) {
    if (want.leave) {
      leave.click();
      return at("over");
    }
    devices();
    const tip = button(/^got it$/i);
    if (tip) tip.click();
    return at("in");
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
    // The page keeps its own copy of the value; the input event updates it.
    name.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(name, want.name);
    name.dispatchEvent(new Event("input", { bubbles: true }));
    return at("lobby");
  }
  devices();
  const join = button(/^(ask to join|join now|join anyway|join the call now|join the waiting room|join as a viewer)/i);
  if (join) {
    if (!join.disabled && join.getAttribute("aria-disabled") !== "true") {
      join.click();
      kept.asked = true;
    }
    return at("lobby");
  }
  // The button is gone once it was pressed: the others now see the request.
  return at(kept.asked ? "waiting" : "lobby");
})
