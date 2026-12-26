// Doing it once to save it as a workflow. The page script (browser.js, op
// "record") notes what the user really clicks, types and chooses; this turns
// the notes into steps. A password, card number or one-time code is never
// read, not even its length: a sign-in becomes one step that hands the page
// to the user. What was typed becomes an input, filled in with what it was.
use serde::{Deserialize, Serialize};

use super::model::{Act, Choice, Input, OnError, Step, Target, Workflow};
use super::short;

/// One thing the user did, as the page script tells it.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Event {
    pub id: String,
    /// click, type, select, enter, secret or page (a new address).
    pub kind: String,
    pub target: Target,
    pub value: String,
    pub url: String,
    pub at: u64,
}

/// What the user adds from the recording bar.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Keep what the page (or the selection) says.
    Read,
    Approve,
    Decide,
    Undo,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Tape {
    pub steps: Vec<Step>,
    pub inputs: Vec<Input>,
    /// The page a step was done on, beside `steps`.
    #[serde(skip)]
    on: Vec<String>,
    #[serde(skip)]
    seen: Vec<String>,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    last_at: u64,
    #[serde(skip)]
    signing_in: bool,
    #[serde(skip)]
    next: usize,
}

/// An address without what changes from visit to visit.
fn place(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/')
}

fn host(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or("")
}

fn like_sign_in(url: &str) -> bool {
    let url = url.to_lowercase();
    ["login", "signin", "sign-in", "sign_in", "accounts.", "/auth", "sso", "password", "session"].iter().any(|w| url.contains(w))
}

impl Tape {
    pub fn start(url: &str) -> Tape {
        let mut tape = Tape::default();
        tape.push(Act::Open { url: url.to_string() }, "", url);
        tape.url = url.to_string();
        tape
    }

    fn push(&mut self, act: Act, save: &str, url: &str) {
        self.next += 1;
        let id = format!("{}-{}", act.kind(), self.next);
        self.steps.push(Step { id, title: String::new(), save: save.into(), next: String::new(), on_error: OnError::Stop, act });
        self.on.push(url.to_string());
        self.signing_in = false;
    }

    fn name_for(&self, label: &str) -> String {
        let base: String = super::model::slug(label).replace('-', "_").chars().take(24).collect();
        let base = base.trim_matches('_').to_string();
        let base = if base.starts_with(|c: char| c.is_ascii_lowercase()) { base } else { format!("text_{base}").trim_end_matches('_').to_string() };
        let taken = |n: &str| self.inputs.iter().any(|i| i.name == n) || self.steps.iter().any(|s| s.save == n) || n == "today";
        (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") }).find(|n| !taken(n)).unwrap_or(base)
    }

    pub fn hear(&mut self, event: Event) {
        if !event.id.is_empty() {
            if self.seen.contains(&event.id) {
                return;
            }
            self.seen.push(event.id.clone());
        }
        let moved = place(&event.url) != place(&self.url);
        match event.kind.as_str() {
            "page" => {
                // It moved because of the last click; by itself, the user
                // went there from the address bar.
                let followed = event.at.saturating_sub(self.last_at) < 6_000;
                if moved && self.signing_in && !like_sign_in(&event.url) {
                    self.signing_in = false;
                } else if moved && !followed && !self.signing_in {
                    self.push(Act::Open { url: event.url.clone() }, "", &event.url);
                }
                self.url = event.url;
                return;
            }
            // On the sign-in page everything belongs to the sign-in.
            _ if self.signing_in && (!moved || host(&event.url) == host(&self.url) && like_sign_in(&event.url)) => {
                self.last_at = event.at;
                return;
            }
            "secret" => self.sign_in(&event.url),
            "click" => self.push(Act::Click { target: event.target, ask: false }, "", &event.url),
            "select" => self.push(Act::Select { target: event.target, option: event.value }, "", &event.url),
            "type" => self.typed(event.clone()),
            "enter" => match self.steps.last_mut().map(|s| &mut s.act) {
                Some(Act::Type { target, submit, .. }) if target.selector == event.target.selector => *submit = true,
                _ => self.push(Act::Key { key: "Enter".into() }, "", &event.url),
            },
            _ => return,
        }
        if !moved || event.kind != "page" {
            self.url = event.url;
        }
        self.last_at = event.at;
    }

    fn typed(&mut self, event: Event) {
        // The same field again: only the last words count.
        if let Some(Act::Type { target, text, .. }) = self.steps.last().map(|s| &s.act) {
            if target.selector == event.target.selector && !target.selector.is_empty() {
                let name = text.trim_matches(['{', '}']).to_string();
                if let Some(input) = self.inputs.iter_mut().find(|i| i.name == name) {
                    input.default = event.value;
                }
                return;
            }
        }
        if event.value.trim().is_empty() {
            return;
        }
        let label = if event.target.text.is_empty() { "text".to_string() } else { short(&event.target.text, 40) };
        let name = self.name_for(&label);
        self.push(Act::Type { target: event.target, text: format!("{{{{{name}}}}}"), submit: false }, "", &event.url);
        self.inputs.push(Input { name, label, default: event.value, required: true, ..Input::default() });
    }

    /// The name and the clicks just before a password are part of signing in.
    fn sign_in(&mut self, url: &str) {
        while let (Some(step), Some(on)) = (self.steps.last(), self.on.last()) {
            let same = place(on) == place(url) || (host(on) == host(url) && like_sign_in(on));
            let part = matches!(step.act, Act::Type { .. } | Act::Click { .. } | Act::Key { .. } | Act::Select { .. });
            if !(same && part) {
                break;
            }
            self.drop_last();
        }
        self.push(Act::Handoff { message: format!("Sign in to {}", host(url)), signed_in: true, until_text: String::new() }, "", url);
        self.signing_in = true;
    }

    fn drop_last(&mut self) {
        self.on.pop();
        if let Some(Step { act: Act::Type { text, .. }, .. }) = self.steps.pop() {
            let name = text.trim_matches(['{', '}']).to_string();
            self.inputs.retain(|i| i.name != name);
        }
    }

    /// `target`: what is selected in the page, for Read.
    pub fn mark(&mut self, mark: Mark, target: Target) {
        let url = self.url.clone();
        match mark {
            Mark::Read => {
                let name = self.name_for("page text");
                self.push(Act::Read { target }, &name, &url);
            }
            Mark::Approve => self.push(Act::Approve { message: "Go on?".into(), detail: String::new() }, "", &url),
            Mark::Decide => {
                // It judges what was read last; without that, it reads first.
                let read = self.steps.iter().rev().find(|s| matches!(s.act, Act::Read { .. })).map(|s| s.save.clone());
                let about = read.unwrap_or_else(|| {
                    let name = self.name_for("page text");
                    self.push(Act::Read { target }, &name, &url);
                    name
                });
                let option = |label: &str, next: &str| Choice { label: label.into(), when: String::new(), next: next.into() };
                self.push(
                    Act::Decide { question: "Should it go on?".into(), about: format!("{{{{{about}}}}}"), options: vec![option("Go on", ""), option("Stop", "end")] },
                    "",
                    &url,
                );
            }
            // The page it opened first stays.
            Mark::Undo if self.steps.len() > 1 => {
                self.drop_last();
                self.signing_in = false;
            }
            Mark::Undo => {}
        }
    }

    pub fn finish(self, name: &str) -> Workflow {
        let name = if name.trim().is_empty() { format!("On {}", host(&self.on[0])) } else { name.trim().to_string() };
        let mut steps = self.steps;
        for step in &mut steps {
            step.title = super::engine::title(step);
        }
        Workflow { name, about: String::new(), inputs: self.inputs, steps, made_by: "recording".into(), ..Workflow::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::problems;
    use super::*;

    fn event(kind: &str, selector: &str, text: &str, value: &str, url: &str, at: u64) -> Event {
        Event { id: format!("{kind}{at}"), kind: kind.into(), target: Target { selector: selector.into(), text: text.into(), ..Target::default() }, value: value.into(), url: url.into(), at }
    }

    fn kinds(tape: &Tape) -> Vec<&str> {
        tape.steps.iter().map(|s| s.act.kind()).collect()
    }

    #[test]
    fn a_search_becomes_an_input_and_can_run() {
        let mut tape = Tape::start("https://shop.test/");
        tape.hear(event("type", "#q", "Search", "blue s", "https://shop.test/", 1_000));
        tape.hear(event("type", "#q", "Search", "blue shoes", "https://shop.test/", 1_200));
        tape.hear(event("enter", "#q", "Search", "", "https://shop.test/", 1_300));
        tape.hear(event("page", "", "", "", "https://shop.test/find?q=1", 2_000));
        tape.hear(event("click", "#r1", "First result", "", "https://shop.test/find?q=1", 3_000));
        // Told twice, kept once.
        tape.hear(event("click", "#r1", "First result", "", "https://shop.test/find?q=1", 3_000));
        assert_eq!(kinds(&tape), ["open", "type", "click"]);
        assert!(matches!(&tape.steps[1].act, Act::Type { text, submit: true, .. } if text == "{{search}}"));
        assert_eq!((tape.inputs[0].name.as_str(), tape.inputs[0].default.as_str()), ("search", "blue shoes"));
        tape.mark(Mark::Decide, Target::default());
        assert_eq!(kinds(&tape), ["open", "type", "click", "read", "decide"]);
        let flow = tape.finish("Find shoes");
        assert_eq!(problems(&flow), vec![]);
        assert!(flow.steps.iter().all(|s| !s.title.is_empty()));
    }

    #[test]
    fn a_sign_in_keeps_neither_name_nor_password() {
        let mut tape = Tape::start("https://mail.test/login");
        tape.hear(event("type", "#user", "Email", "a@b.c", "https://mail.test/login", 1_000));
        tape.hear(event("secret", "#pass", "", "", "https://mail.test/login", 2_000));
        tape.hear(event("click", "#go", "Sign in", "", "https://mail.test/login", 3_000));
        tape.hear(event("page", "", "", "", "https://mail.test/inbox", 4_000));
        tape.hear(event("click", "#m1", "Invoice", "", "https://mail.test/inbox", 5_000));
        assert_eq!(kinds(&tape), ["open", "handoff", "click"]);
        assert!(tape.inputs.is_empty());
        assert!(!serde_json::to_string(&tape.steps).unwrap().contains("a@b.c"));
    }

    #[test]
    fn going_somewhere_by_hand_is_a_step_and_undo_takes_one_back() {
        let mut tape = Tape::start("https://a.test/");
        tape.hear(event("page", "", "", "", "https://b.test/", 60_000));
        assert_eq!(kinds(&tape), ["open", "open"]);
        tape.mark(Mark::Undo, Target::default());
        tape.mark(Mark::Undo, Target::default());
        assert_eq!(kinds(&tape), ["open"]);
    }
}
