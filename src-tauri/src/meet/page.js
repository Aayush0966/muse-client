// Runs in the meeting page once a second: moves one step towards the call and
// says where it is. It presses only what a guest would press. The page is
// opened in English (hl=en), so the labels are known.
((want) => {
  const seen = (e) => !!e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden";
  const all = (q) => [...document.querySelectorAll(q)].filter(seen);
  const words = (e) => (e.innerText || "").trim();
  const label = (e) => e.getAttribute("aria-label") || "";
  const button = (re) => all("button, [role=button]").find((b) => re.test(words(b)) || re.test(label(b)));
  const text = document.body ? document.body.innerText : "";
  const at = (where, note = "") => JSON.stringify({ at: where, note, title: (document.title || "").replace(/^Meet\s*[-–:]?\s*/, "").trim() });

  // The microphone follows the Talk switch, and the camera stays off.
  const devices = () => {
    const mic = all("[data-is-muted]").find((b) => /microphone/i.test(label(b)));
    if (mic && (mic.dataset.isMuted === "true") === want.talk && !mic.disabled) mic.click();
    const camera = all("[data-is-muted=false]").find((b) => /camera/i.test(label(b)));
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
  const gone = text.match(/you('ve| have)? left the meeting|you've been removed from the meeting|the (meeting|call) has ended/i);
  if (gone) return at("over", gone[0]);
  const refused = text.match(
    /you can't join this (video )?call|your request to join was denied|denied your request to join|no one responded to your request[^.\n]*|check your meeting code|invalid video call name|this meeting is (locked|full)/i,
  );
  if (refused) return at("refused", refused[0]);
  if (/asking to (join|be let in)|let(s)? you in|please wait until a meeting host/i.test(text) && !button(/^(ask to join|join now)$/i)) return at("waiting");

  const name = all("input[type=text]").find((i) => /your name/i.test(label(i) + i.placeholder));
  if (name && name.value !== want.name) {
    // The page keeps its own copy of the value; the input event updates it.
    name.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(name, want.name);
    name.dispatchEvent(new Event("input", { bubbles: true }));
    return at("lobby");
  }
  devices();
  const join = button(/^(ask to join|join now|join anyway)$/i);
  if (join && !join.disabled && join.getAttribute("aria-disabled") !== "true") join.click();
  return at("lobby");
})
