// The runner: takes a workflow through its steps, one at a time, and keeps a
// trail of what each did. It knows nothing of windows or accounts; those are
// behind `Host`, so the tests run the real runner against a pretend one.
//
// What it promises:
// - A page's text, a command's output and Muse's words are values. They are
//   put where the workflow says and never decide what runs.
// - A command that can change something runs only if its exact line was on
//   the yes the user gave just before it. Otherwise it asks by itself.
// - An element that moved is used only after the user agrees it is the one.
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::heal::{self, Verdict};
use super::model::{Act, Input, InputKind, OnError, Step, Target, Vars, Workflow, fill};
use super::{now_ms, short};

/// Steps one run may take: a loop that never ends stops here.
const MOST_VISITS: usize = 200;
/// Characters of one step's result kept in the run.
const MOST_OUTPUT: usize = 24_000;
/// Characters of one value handed to Muse.
const MOST_ASKED: usize = 24_000;
/// How long a question to the user stays open.
pub const PATIENCE_USER: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Running,
    /// For the user: `Run::waiting` says for what.
    Waiting,
    Done,
    Failed,
    Stopped,
    /// Only for steps: went wrong, and the run went on without it.
    Skipped,
}

impl Status {
    pub fn over(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Stopped)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Visit {
    pub step: String,
    pub title: String,
    pub kind: String,
    pub status: Status,
    pub started: u64,
    pub ended: u64,
    /// What happened, in one line.
    pub note: String,
    pub output: String,
    /// The step it went to.
    pub next: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Waiting {
    /// approve, command, click, heal, choose, handoff, stuck or takeover.
    pub kind: String,
    pub title: String,
    pub detail: String,
    /// The question's id in approvals.rs, for a yes or no.
    pub approval: Option<u64>,
    /// Otherwise: what may be answered.
    pub options: Vec<String>,
    /// For heal: what was recorded, what looks like it, how alike.
    pub was: Option<Target>,
    pub now: Option<Target>,
    pub score: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Run {
    pub id: String,
    pub workflow: String,
    pub name: String,
    pub version: u32,
    pub account: String,
    /// "you" or "muse".
    pub by: String,
    pub status: Status,
    pub started: u64,
    pub ended: u64,
    /// What was typed for the inputs; secrets are left out.
    pub inputs: Vars,
    pub trail: Vec<Visit>,
    pub waiting: Option<Waiting>,
    /// How it ended, in a sentence.
    pub message: String,
    /// The page tab it works in, and the address that was opened.
    pub tab: Option<String>,
    pub url: String,
    /// What the steps saved, for trying again from a step.
    pub vars: Vars,
    /// The workflow as it was when it ran.
    pub flow: Workflow,
}

/// What the runner and the user share while it runs.
#[derive(Default)]
pub struct Control {
    stop: AtomicBool,
    answer: Mutex<Option<String>>,
}

impl Control {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn answer(&self, text: String) {
        if let Ok(mut answer) = self.answer.lock() {
            *answer = Some(text);
        }
    }
    fn take(&self) -> Option<String> {
        self.answer.lock().ok()?.take()
    }
}

/// A command looked at before it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Vetted {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// Exactly what the user is shown.
    pub line: String,
    pub changes: bool,
    pub destructive: bool,
}

pub trait Host: Sync {
    /// Something in the run changed: save it and show it.
    fn publish(&self, run: &Run);
    /// Open a page in a new tab and return the tab.
    fn open(&self, account: &str, url: &str) -> Result<String, String>;
    fn close(&self, tab: &str);
    fn tabs(&self, account: &str) -> Vec<String>;
    /// Do something in the page (browser.js), marked as Muse working there.
    fn act(&self, tab: &str, data: Value, doing: &'static str) -> Result<Value, String>;
    /// Look at the page without marking it.
    fn look(&self, tab: &str, data: Value) -> Result<Value, String>;
    /// The user has taken the tab over.
    fn taken(&self, tab: &str) -> bool;
    /// Leave the page to the user and say why.
    fn hand_over(&self, tab: &str, message: &str);
    /// A desktop app step (app_focus/app_key/app_type/app_check/app_pick),
    /// already filled with values. Returns (note, output).
    fn desktop(&self, _act: &Act) -> Result<(String, String), String> {
        Err("desktop app steps need the real app".into())
    }
    fn vet(&self, argv: &[String], cwd: &str) -> Result<Vetted, String>;
    fn command(&self, command: &Vetted, seconds: u32, control: &Control) -> Result<String, String>;
    /// Ask yes or no. `at` hears the question's id.
    fn ask(&self, account: &str, title: &str, detail: &str, control: &Control, at: &mut dyn FnMut(u64)) -> Result<bool, String>;
    /// Tell the user something waits for a choice.
    fn nudge(&self, run: &Run, title: &str, detail: &str);
    fn muse(&self, account: &str, prompt: &str, control: &Control, draft: &mut (dyn FnMut(&str) + Send)) -> Result<String, String>;
    /// The user agreed: this is the step's target from now on.
    fn healed(&self, workflow: &str, step: &str, was: &Target, now: &Target);
    fn today(&self) -> String;
    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }
    /// How long to look for an element before saying it is gone.
    fn patience(&self) -> Duration {
        Duration::from_secs(8)
    }
}

enum Halt {
    Stopped,
    Failed(String),
    /// The user said no. That ends the run whatever the step says about errors.
    No,
    /// The user chose to go on without this step.
    Passed,
}

impl From<String> for Halt {
    fn from(text: String) -> Self {
        Halt::Failed(text)
    }
}

#[derive(Default)]
struct Did {
    note: String,
    output: String,
    /// Where a branch leads; None follows the step's own `next`.
    next: Option<String>,
    /// The run ends here: (failed, message).
    end: Option<(bool, String)>,
}

fn note(text: impl Into<String>) -> Did {
    Did { note: text.into(), ..Did::default() }
}

pub struct Runner<'a, H: Host> {
    host: &'a H,
    control: &'a Control,
    run: Run,
    vars: Vars,
    /// Values that are never written down.
    secrets: Vec<String>,
    /// Command lines on the last yes, each good for one run.
    granted: Vec<String>,
}

/// What a step is called when it has no title of its own.
pub fn title(step: &Step) -> String {
    if !step.title.trim().is_empty() {
        return step.title.clone();
    }
    let on = |t: &Target| short(if t.text.is_empty() { &t.selector } else { &t.text }, 40);
    match &step.act {
        Act::Open { url } => format!("Open {}", short(url.split("://").last().unwrap_or(url), 40)),
        Act::Click { target, .. } => format!("Click {}", on(target)),
        Act::Type { target, .. } => format!("Fill in {}", on(target)),
        Act::Select { target, option } => format!("Choose {} in {}", short(option, 24), on(target)),
        Act::Key { key } => format!("Press {key}"),
        Act::Wait { text, url, gone, .. } => format!("Wait until {} {}", short(if text.is_empty() { url } else { text }, 32), if *gone { "is gone" } else { "shows" }),
        Act::Read { target } if target.is_empty() => "Read the page".into(),
        Act::Read { target } if target.text.is_empty() => "Read part of the page".into(),
        Act::Read { target } => format!("Read {}", on(target)),
        Act::AppFocus { app } => format!("Focus {app}"),
        Act::AppKey { app, key } => format!("Press {key} in {app}"),
        Act::AppType { app, .. } => format!("Type in {app}"),
        Act::AppCheck { app, text, .. } => format!("Screenshot {app}: shows {}?", short(text, 32)),
        Act::AppPick { app, text } => format!("Pick {} in {app}", short(text, 32)),
        Act::Command { argv, .. } => format!("Run {}", short(&argv.join(" "), 40)),
        Act::Check { .. } => "Check".into(),
        Act::Decide { question, .. } => short(question, 60),
        Act::Write { prompt } => short(prompt, 60),
        Act::Approve { message, .. } => short(message, 60),
        Act::Handoff { message, .. } => short(message, 60),
        Act::Finish { failed: true, .. } => "Stop here".into(),
        Act::Finish { .. } => "Done".into(),
    }
}

impl<'a, H: Host> Runner<'a, H> {
    pub fn new(host: &'a H, control: &'a Control, mut run: Run, inputs: Vars) -> Self {
        let secret = |i: &&Input| i.kind == InputKind::Secret;
        let secrets: Vec<String> = run.flow.inputs.iter().filter(secret).filter_map(|i| inputs.get(&i.name)).filter(|v| !v.is_empty()).cloned().collect();
        let mut vars = run.vars.clone();
        vars.extend(inputs.clone());
        vars.insert("today".into(), host.today());
        run.inputs = inputs.into_iter().filter(|(k, _)| !run.flow.inputs.iter().any(|i| secret(&i) && i.name == *k)).collect();
        Runner { host, control, run, vars, secrets, granted: Vec::new() }
    }

    fn hide(&self, text: &str) -> String {
        self.secrets.iter().filter(|s| s.len() > 2).fold(text.to_string(), |t, s| t.replace(s.as_str(), "•••"))
    }

    /// A step's title with its values filled in ("Search for El", never
    /// "Search for {{friend}}"), secrets hidden.
    fn filled_title(&self, step: &Step) -> String {
        let raw = title(step);
        self.hide(&fill(&raw, &self.vars).unwrap_or(raw))
    }

    /// What this step is doing right now, for the live run view: a human
    /// label with the concrete target, never a secret value.
    fn doing(&self, step: &Step) -> String {
        let filled = |text: &str| self.hide(&fill(text, &self.vars).unwrap_or_else(|_| text.to_string()));
        let on = |t: &Target| short(&filled(if t.text.is_empty() { &t.selector } else { &t.text }), 40);
        let label = match &step.act {
            Act::Open { url } => format!("Opening {}…", short(filled(url).split("://").last().unwrap_or_default(), 40)),
            Act::Click { target, .. } => format!("Clicking “{}”", on(target)),
            Act::Type { target, text, .. } => {
                if self.run.flow.secret_in(text) {
                    "Typing a secret…".into()
                } else {
                    format!("Typing into “{}”", on(target))
                }
            }
            Act::Select { target, option } => format!("Choosing “{}” in “{}”", short(&filled(option), 24), on(target)),
            Act::Key { key } => format!("Pressing {}…", filled(key)),
            Act::Wait { text, url, gone, .. } => {
                format!("Waiting for “{}” to {}…", short(&filled(if text.is_empty() { url } else { text }), 32), if *gone { "go away" } else { "show" })
            }
            Act::Read { .. } => "Reading the page…".into(),
            // Desktop steps carry human titles ("Search for El", "Type the
            // message"); those say it best and never echo typed values.
            Act::AppFocus { app } => format!("Focusing {}…", filled(app)),
            Act::AppKey { app, key } => format!("Pressing {} in {}…", filled(key), filled(app)),
            Act::AppType { text, .. } if self.run.flow.secret_in(text) => "Typing a secret…".into(),
            Act::AppType { .. } | Act::AppCheck { .. } | Act::AppPick { .. } => format!("{}…", self.filled_title(step)),
            Act::Command { argv, .. } => format!("Running {}…", argv.first().map(|a| short(&filled(a), 40)).unwrap_or_default()),
            Act::Check { .. } => "Checking…".into(),
            Act::Decide { .. } => "Asking Muse to decide…".into(),
            Act::Write { .. } => "Asking Muse to write…".into(),
            Act::Approve { .. } => "Waiting for your approval…".into(),
            Act::Handoff { .. } => "Waiting for you…".into(),
            Act::Finish { .. } => "Finishing…".into(),
        };
        self.hide(&label)
    }

    fn publish(&mut self) {
        let secret = |k: &str| self.run.flow.inputs.iter().any(|i| i.kind == InputKind::Secret && i.name == k);
        self.run.vars = self.vars.iter().filter(|(k, _)| !secret(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        self.host.publish(&self.run);
    }

    fn visit(&mut self) -> &mut Visit {
        // begin() has pushed one before any step runs.
        self.run.trail.last_mut().expect("a step is running")
    }

    fn stopping(&self) -> Result<(), Halt> {
        if self.control.stopped() { Err(Halt::Stopped) } else { Ok(()) }
    }

    /// Run from step `at` to the end.
    pub fn go(mut self, from: usize) -> Run {
        let mut at = Some(from);
        let ended = loop {
            let Some(step) = at.and_then(|i| self.run.flow.steps.get(i)).cloned() else {
                // Without a last word of its own, it ends with what it read.
                let found = self.run.trail.iter().rev().find(|v| matches!(v.kind.as_str(), "read" | "write" | "command") && v.status == Status::Done && !v.output.trim().is_empty());
                break (Status::Done, found.map_or("Every step is done".to_string(), |v| short(v.output.trim(), 600)));
            };
            let here = at.unwrap_or_default();
            if self.control.stopped() {
                break (Status::Stopped, "Stopped by you".into());
            }
            if self.run.trail.len() >= MOST_VISITS {
                break (Status::Failed, format!("Stopped after {MOST_VISITS} steps: it goes round in a circle"));
            }
            // Live from the first moment: filled title + what it is doing,
            // published before the step runs so every surface can show it.
            let (title, doing) = (self.filled_title(&step), self.doing(&step));
            self.run.trail.push(Visit { step: step.id.clone(), title, kind: step.act.kind().into(), started: now_ms(), note: doing, ..Visit::default() });
            self.run.status = Status::Running;
            self.publish();
            let result = self.act(&step);
            self.run.waiting = None;
            self.run.status = Status::Running;
            let (status, did) = match result {
                Ok(did) => (Status::Done, did),
                Err(Halt::Passed) => (Status::Skipped, note("Skipped by you")),
                Err(Halt::Failed(why)) if step.on_error == OnError::Skip => (Status::Skipped, note(why)),
                Err(halt) => {
                    let (status, why) = match halt {
                        Halt::Failed(why) => (Status::Failed, sentence(&why)),
                        Halt::No => (Status::Stopped, "You said no".into()),
                        _ => (Status::Stopped, "Stopped by you".into()),
                    };
                    let why = self.hide(&why);
                    let visit = self.visit();
                    (visit.status, visit.note, visit.ended) = (status, why.clone(), now_ms());
                    break (status, why);
                }
            };
            if !step.save.is_empty() {
                self.vars.insert(step.save.clone(), did.output.clone());
            }
            let next = did.next.unwrap_or_else(|| step.next.clone());
            at = self.run.flow.after(here, &next);
            let to = at.map(|i| self.run.flow.steps[i].id.clone()).unwrap_or_default();
            let (words, output) = (self.hide(&did.note), self.hide(&short(&did.output, MOST_OUTPUT)));
            let visit = self.visit();
            (visit.status, visit.note, visit.output, visit.ended, visit.next) = (status, words, output, now_ms(), to);
            if let Some((failed, message)) = did.end {
                self.visit().next.clear();
                break (if failed { Status::Failed } else { Status::Done }, self.hide(&message));
            }
            self.publish();
        };
        (self.run.status, self.run.message) = ended;
        self.run.ended = now_ms();
        self.run.waiting = None;
        if self.run.status == Status::Done {
            // Finished with the page: a failed run leaves it to be looked at.
            if let Some(tab) = self.run.tab.take() {
                if !self.host.taken(&tab) {
                    self.host.close(&tab);
                }
            }
        }
        self.publish();
        self.run
    }

    // ------------------------------------------------------ the steps ----

    fn act(&mut self, step: &Step) -> Result<Did, Halt> {
        // A yes covers only what comes right after it.
        if !matches!(step.act, Act::Command { .. } | Act::Approve { .. }) {
            self.granted.clear();
        }
        match &step.act {
            Act::Open { url } => self.open(url),
            Act::Click { target, ask } => {
                let selector = self.find(step, target, "click")?;
                if *ask {
                    let what = short(&fill(if target.text.is_empty() { &target.selector } else { &target.text }, &self.vars)?, 80);
                    let url = self.page_url();
                    self.yes("click", &format!("Click “{what}”?"), &format!("On {url}"))?;
                }
                let tab = self.tab()?;
                let before = self.host.tabs(&self.run.account);
                let v = self.on_page(json!({"op": "click", "selector": selector}), "Clicking")?;
                self.settle(&tab);
                self.follow(&before)?;
                Ok(note(format!("Clicked “{}”", short(v["clicked"]["text"].as_str().unwrap_or_default(), 60))))
            }
            Act::Type { target, text, submit } => {
                let words = fill(text, &self.vars)?;
                let selector = self.find(step, target, "type")?;
                self.on_page(json!({"op": "type", "selector": selector, "text": words, "submit": submit}), "Typing")?;
                if *submit {
                    let tab = self.tab()?;
                    self.settle(&tab);
                }
                let secret = self.run.flow.secret_in(text);
                Ok(note(if secret { "Typed a secret".to_string() } else { format!("Typed “{}”", short(&words, 80)) }))
            }
            Act::Select { target, option } => {
                let option = fill(option, &self.vars)?;
                let selector = self.find(step, target, "select")?;
                self.on_page(json!({"op": "select", "selector": selector, "option": option}), "Selecting")?;
                Ok(note(format!("Chose “{}”", short(&option, 80))))
            }
            Act::Key { key } => {
                let key = fill(key, &self.vars)?;
                self.on_page(json!({"op": "key", "key": key}), "Pressing a key")?;
                let tab = self.tab()?;
                self.settle(&tab);
                Ok(note(format!("Pressed {key}")))
            }
            Act::Wait { text, url, gone, seconds } => self.wait(&fill(text, &self.vars)?, &fill(url, &self.vars)?, *gone, *seconds),
            Act::Read { target } => {
                let tab = self.tab()?;
                self.settle(&tab);
                let selector = if target.is_empty() { None } else { Some(self.find(step, target, "read")?) };
                let v = self.on_page(json!({"op": "read", "selector": selector, "max_chars": MOST_OUTPUT}), "Reading page")?;
                let text = v["text"].as_str().unwrap_or_default().trim().to_string();
                if text.is_empty() {
                    return Err(Halt::Failed("there is no text to read there".into()));
                }
                Ok(Did { note: format!("Read {} characters from {}", text.chars().count(), v["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("the page")), output: text, ..Did::default() })
            }
            Act::AppFocus { .. } | Act::AppKey { .. } | Act::AppType { .. } | Act::AppCheck { .. } | Act::AppPick { .. } => {
                let filled = match &step.act {
                    Act::AppFocus { app } => Act::AppFocus { app: fill(app, &self.vars)? },
                    Act::AppKey { app, key } => Act::AppKey { app: fill(app, &self.vars)?, key: fill(key, &self.vars)? },
                    Act::AppType { app, text, submit } => Act::AppType { app: fill(app, &self.vars)?, text: fill(text, &self.vars)?, submit: *submit },
                    Act::AppCheck { app, text, mode } => Act::AppCheck { app: fill(app, &self.vars)?, text: fill(text, &self.vars)?, mode: fill(mode, &self.vars)? },
                    Act::AppPick { app, text } => Act::AppPick { app: fill(app, &self.vars)?, text: fill(text, &self.vars)? },
                    _ => unreachable!(),
                };
                self.stopping()?;
                let (note, output) = self.host.desktop(&filled).map_err(|e| self.told(e))?;
                Ok(Did { note, output, ..Did::default() })
            }
            Act::Command { argv, cwd, seconds, until } => self.command(argv, cwd, *seconds, until.as_ref()),
            Act::Check { branches } => {
                for (i, branch) in branches.iter().enumerate() {
                    if branch.test.holds(&self.vars)? {
                        let label = if branch.label.is_empty() { format!("Way {}", i + 1) } else { branch.label.clone() };
                        return Ok(Did { note: label.clone(), output: format!("{label}: {}", branch.test.say(&self.vars)), next: Some(branch.next.clone()), ..Did::default() });
                    }
                }
                Ok(Did { note: "Nothing in the way".into(), output: branches.iter().map(|b| format!("Not so: {}", b.test.say(&self.vars))).collect::<Vec<_>>().join("\n"), ..Did::default() })
            }
            Act::Decide { question, about, options } => {
                let question = fill(question, &self.vars)?;
                let about = short(&fill(about, &self.vars)?, MOST_ASKED);
                let when: Vec<(String, String)> = options.iter().map(|o| Ok((o.label.clone(), fill(&o.when, &self.vars)?))).collect::<Result<_, String>>()?;
                let prompt = super::ask::decide(&question, &about, &when);
                let said = self.muse(&prompt, false).and_then(|reply| super::ask::choice(&reply, &when).ok_or_else(|| Halt::Failed("it was not sure".into())));
                let (pick, why) = match said {
                    Ok((pick, why)) => (pick, if why.is_empty() { format!("Muse chose “{}”", options[pick].label) } else { why }),
                    Err(Halt::Stopped) => return Err(Halt::Stopped),
                    Err(halt) => {
                        let why = if let Halt::Failed(why) = halt { why } else { String::new() };
                        let labels: Vec<String> = options.iter().map(|o| o.label.clone()).collect();
                        let pick = self.choose("choose", &question, &format!("Muse left this to you: {}.\n\n{}", why.trim_end_matches('.'), short(&about, 1_500)), labels)?;
                        (pick, format!("You chose “{}”", options[pick].label))
                    }
                };
                Ok(Did { note: why, output: options[pick].label.clone(), next: Some(options[pick].next.clone()), ..Did::default() })
            }
            Act::Write { prompt } => {
                let text = self.muse(&super::ask::write(&short(&fill(prompt, &self.vars)?, MOST_ASKED)), true)?;
                Ok(Did { note: format!("Wrote {} characters", text.chars().count()), output: text.trim().to_string(), ..Did::default() })
            }
            Act::Approve { message, detail } => self.approve(step, message, detail),
            Act::Handoff { message, signed_in, until_text } => self.handoff(&fill(message, &self.vars)?, *signed_in, &fill(until_text, &self.vars)?),
            Act::Finish { message, failed } => {
                let text = fill(message, &self.vars)?;
                let said = if text.trim().is_empty() { if *failed { "Stopped here" } else { "Done" }.to_string() } else { text };
                Ok(Did { note: short(&said, 200), output: said.clone(), end: Some((*failed, said)), ..Did::default() })
            }
        }
    }

    fn open(&mut self, url: &str) -> Result<Did, Halt> {
        let url = fill(url, &self.vars)?;
        let old = self.run.tab.clone();
        let tab = self.host.open(&self.run.account, &url)?;
        self.run.tab = Some(tab.clone());
        self.run.url = url.clone();
        if let Some(old) = old.filter(|old| !self.host.taken(old)) {
            self.host.close(&old);
        }
        self.publish();
        self.settle(&tab);
        let seen = self.host.look(&tab, json!({"op": "probe"})).map_err(|_| Halt::Failed(format!("{} did not load", short(&url, 80))))?;
        let name = seen["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(&url).to_string();
        Ok(note(format!("Opened {}", short(&name, 80))))
    }

    fn tab(&self) -> Result<String, Halt> {
        self.run.tab.clone().ok_or_else(|| Halt::Failed("no page is open: a step before this one must open it".into()))
    }

    fn page_url(&self) -> String {
        let at = self.run.tab.as_ref().and_then(|tab| self.host.look(tab, json!({"op": "info"})).ok());
        at.and_then(|v| v["url"].as_str().map(String::from)).unwrap_or_else(|| self.run.url.clone())
    }

    /// Do something in the page. While the user has the tab, wait for it back.
    fn on_page(&mut self, data: Value, doing: &'static str) -> Result<Value, Halt> {
        loop {
            self.stopping()?;
            let tab = self.tab()?;
            if self.host.taken(&tab) {
                self.taken(&tab)?;
            }
            match self.host.act(&tab, data.clone(), doing) {
                Err(e) if e == crate::tabs::TAKEOVER_ERROR => continue,
                other => return other.map_err(Halt::Failed),
            }
        }
    }

    fn taken(&mut self, tab: &str) -> Result<(), Halt> {
        self.wait_for(Waiting { kind: "takeover".into(), title: "You have the page".into(), detail: "It goes on when you hand the tab back.".into(), ..Waiting::default() });
        while self.host.taken(tab) {
            self.stopping()?;
            self.host.pause(Duration::from_millis(300));
        }
        self.go_on();
        Ok(())
    }

    /// Until the page has loaded and stopped changing, or it takes too long.
    fn settle(&self, tab: &str) {
        let end = Instant::now() + self.host.patience() * 2;
        let mut last = Value::Null;
        // Let a click's navigation begin before believing "loaded".
        self.host.pause(Duration::from_millis(250));
        while Instant::now() < end && !self.control.stopped() {
            if let Ok(v) = self.host.look(tab, json!({"op": "probe"})) {
                let now = json!([v["url"], v["text_len"], v["text_tail"]]);
                if v["ready"] == true && now == last {
                    return;
                }
                last = now;
            }
            self.host.pause(Duration::from_millis(250));
        }
    }

    /// A click may have opened a new tab: the run moves on there.
    fn follow(&mut self, before: &[String]) -> Result<(), Halt> {
        let new = self.host.tabs(&self.run.account).into_iter().rfind(|t| !before.contains(t));
        if let Some(tab) = new {
            let old = self.run.tab.replace(tab.clone());
            if let Some(old) = old.filter(|old| !self.host.taken(old)) {
                self.host.close(&old);
            }
            self.settle(&tab);
            self.run.url = self.page_url();
            self.publish();
        }
        Ok(())
    }

    fn wait(&mut self, text: &str, url: &str, gone: bool, seconds: u32) -> Result<Did, Halt> {
        let end = Instant::now() + Duration::from_secs(u64::from(seconds.clamp(1, 600)));
        let probe = if gone { json!({"op": "probe", "gone_text": text}) } else { json!({"op": "probe", "text_match": text}) };
        let what = if text.is_empty() { url } else { text };
        loop {
            self.stopping()?;
            let tab = self.tab()?;
            if let Ok(v) = self.host.look(&tab, probe.clone()) {
                let at = v["url"].as_str().unwrap_or_default();
                let url_ok = url.is_empty() || at.contains(url) != gone;
                if v["ready"] == true && url_ok && (text.is_empty() || v["satisfied"] == true) {
                    return Ok(note(format!("“{}” {}", short(what, 60), if gone { "is gone" } else { "is there" })));
                }
            }
            if Instant::now() >= end {
                return Err(Halt::Failed(format!("“{}” {} within {seconds} seconds", short(what, 60), if gone { "did not go away" } else { "did not show" })));
            }
            self.host.pause(Duration::from_millis(300));
        }
    }

    // ------------------------------------------------ finding elements ----

    /// The selector to act on for `target`, asking the user when it moved.
    fn find(&mut self, step: &Step, target: &Target, mode: &str) -> Result<String, Halt> {
        loop {
            let was = target.fill(&self.vars)?;
            let looked = self.look_for(&was, mode)?;
            let (now, score, by) = match looked {
                (Verdict::Fits(selector), _) => return Ok(selector),
                (Verdict::Moved { to, score }, _) => (Some(to), score, "It is the closest match on the page."),
                (Verdict::Lost, others) => (self.muse_finds(&was, &others)?, 0, "Muse picked it from what is on the page."),
            };
            let name = short(if was.text.is_empty() { &was.selector } else { &was.text }, 60);
            if let Some(now) = now {
                let detail = format!("Looked for: {}\nFound instead: {}\n{by}\n\nYes uses it and updates the workflow.", describe(&was), describe(&now));
                let ask = Waiting { kind: "heal".into(), title: format!("Is this still “{name}”?"), detail, was: Some(was.clone()), now: Some(now.clone()), score, ..Waiting::default() };
                if self.asked(ask)? {
                    let kept = keep_templates(target, &now);
                    if let Some(at) = self.run.flow.at(&step.id) {
                        if let Act::Click { target, .. } | Act::Type { target, .. } | Act::Select { target, .. } | Act::Read { target } = &mut self.run.flow.steps[at].act {
                            *target = kept.clone();
                        }
                    }
                    self.host.healed(&self.run.workflow, &step.id, target, &kept);
                    self.visit().note = format!("Found “{name}” in its new place");
                    return Ok(now.selector);
                }
            }
            if step.on_error == OnError::Skip {
                return Err(Halt::Failed(format!("“{name}” is not on the page")));
            }
            let options = ["Try again", "Skip this step", "Stop"].map(String::from).to_vec();
            match self.choose("stuck", &format!("“{name}” is not on the page"), "Take the tab over to put the page right, then try again.", options)? {
                0 => continue,
                1 => return Err(Halt::Passed),
                _ => return Err(Halt::Failed(format!("“{name}” is not on the page"))),
            }
        }
    }

    fn look_for(&mut self, was: &Target, mode: &str) -> Result<(Verdict, Vec<Target>), Halt> {
        let started = Instant::now();
        loop {
            self.stopping()?;
            let tab = self.tab()?;
            if self.host.taken(&tab) {
                self.taken(&tab)?;
            }
            let (mut verdict, mut others) = (Verdict::Lost, Vec::new());
            if let Ok(v) = self.host.look(&tab, json!({"op": "locate", "mode": mode, "selector": was.selector})) {
                let at: Option<Target> = serde_json::from_value(v["at"].clone()).ok();
                others = serde_json::from_value(v["others"].clone()).unwrap_or_default();
                verdict = heal::judge(was, at.as_ref(), &others);
            }
            // A slow page first shows half of itself: give it time.
            let enough = match &verdict {
                Verdict::Fits(_) => true,
                Verdict::Moved { .. } => started.elapsed() >= self.host.patience() / 2,
                Verdict::Lost => started.elapsed() >= self.host.patience(),
            };
            if enough {
                return Ok((verdict, others));
            }
            self.host.pause(Duration::from_millis(300));
        }
    }

    /// Nothing is close enough: Muse may still know which one it is.
    fn muse_finds(&mut self, was: &Target, others: &[Target]) -> Result<Option<Target>, Halt> {
        let others: Vec<&Target> = others.iter().filter(|o| !o.text.is_empty()).take(60).collect();
        if others.is_empty() {
            return Ok(None);
        }
        match self.muse(&super::ask::find(was, &others), false) {
            Ok(reply) => Ok(super::ask::index(&reply).and_then(|i| others.get(i)).map(|t| (*t).clone())),
            Err(Halt::Stopped) => Err(Halt::Stopped),
            Err(_) => Ok(None),
        }
    }

    // ------------------------------------------------------- commands ----

    fn argv(&self, argv: &[String]) -> Result<Vec<String>, String> {
        argv.iter()
            .map(|raw| {
                let arg = fill(raw, &self.vars)?;
                // A value must not turn into an option of the program.
                if arg.starts_with('-') && !raw.starts_with('-') {
                    return Err(format!("a value starting with “-” cannot be an argument: {}", short(&arg, 40)));
                }
                Ok(arg)
            })
            .collect()
    }

    fn vet(&self, argv: &[String], cwd: &str) -> Result<Vetted, String> {
        self.host.vet(&self.argv(argv)?, &fill(cwd, &self.vars)?)
    }

    fn command(&mut self, argv: &[String], cwd: &str, seconds: u32, until: Option<&super::model::Until>) -> Result<Did, Halt> {
        let command = self.vet(argv, cwd)?;
        if command.changes {
            match self.granted.iter().position(|line| *line == command.line) {
                Some(at) => {
                    self.granted.remove(at);
                }
                None => {
                    let warn = if command.destructive { "\n\nThis can delete or change things." } else { "" };
                    self.yes("command", "Run this command?", &format!("{}{warn}", command.line))?;
                }
            }
        }
        let seconds = seconds.clamp(1, 600);
        let Some(until) = until else {
            let output = self.host.command(&command, seconds, self.control).map_err(|e| self.told(e))?;
            return Ok(ran(output, 1));
        };
        if command.changes {
            return Err(Halt::Failed("only a command that reads can be repeated".into()));
        }
        let end = Instant::now() + Duration::from_secs(u64::from(until.up_to.clamp(1, 6 * 3600)));
        let mut vars = self.vars.clone();
        for round in 1.. {
            let result = self.host.command(&command, seconds, self.control);
            self.stopping()?;
            let last = match result {
                Ok(output) => {
                    vars.insert("output".into(), output.clone());
                    if until.test.holds(&vars)? {
                        return Ok(ran(output, round));
                    }
                    output
                }
                Err(e) => e,
            };
            if Instant::now() >= end {
                return Err(Halt::Failed(format!("It did not get there in time. Last seen: {}", short(last.trim(), 200))));
            }
            let words = self.hide(&format!("{}, looked {round} {}", gist(&last), if round == 1 { "time" } else { "times" }));
            self.visit().note = words;
            self.publish();
            let next = Instant::now() + Duration::from_secs(u64::from(until.every.max(1)));
            while Instant::now() < next {
                self.stopping()?;
                self.host.pause(Duration::from_millis(200));
            }
        }
        Err(Halt::Stopped)
    }

    fn told(&self, error: String) -> Halt {
        if self.control.stopped() { Halt::Stopped } else { Halt::Failed(short(error.trim(), 600)) }
    }

    // ----------------------------------------------------- the user ----

    fn wait_for(&mut self, waiting: Waiting) {
        self.run.status = Status::Waiting;
        self.visit().status = Status::Waiting;
        self.visit().note = self.hide(&format!("Waiting for you: {}", waiting.title));
        self.run.waiting = Some(waiting);
        self.publish();
    }

    fn go_on(&mut self) {
        self.run.status = Status::Running;
        self.visit().status = Status::Running;
        self.visit().note = format!("{}…", self.visit().title);
        self.run.waiting = None;
        self.publish();
    }

    fn asked(&mut self, waiting: Waiting) -> Result<bool, Halt> {
        let (title, detail) = (waiting.title.clone(), waiting.detail.clone());
        self.wait_for(waiting);
        let (host, control, account) = (self.host, self.control, self.run.account.clone());
        let run = &mut self.run;
        let answer = host.ask(&account, &title, &detail, control, &mut |id| {
            if let Some(waiting) = &mut run.waiting {
                waiting.approval = Some(id);
            }
            host.publish(run);
        });
        self.stopping()?;
        self.go_on();
        Ok(answer?)
    }

    /// Yes, or the run ends.
    fn yes(&mut self, kind: &str, title: &str, detail: &str) -> Result<(), Halt> {
        let (title, detail) = (self.hide(title), self.hide(detail));
        if self.asked(Waiting { kind: kind.into(), title, detail, ..Waiting::default() })? { Ok(()) } else { Err(Halt::No) }
    }

    /// The gate lists every command that follows it directly, so one yes
    /// covers them, word for word.
    fn approve(&mut self, step: &Step, message: &str, detail: &str) -> Result<Did, Halt> {
        self.granted.clear();
        let title = fill(message, &self.vars)?;
        let mut text = fill(detail, &self.vars)?;
        let mut lines = Vec::new();
        let mut at = self.run.flow.at(&step.id).and_then(|i| self.run.flow.after(i, &step.next));
        while let Some((i, Act::Command { argv, cwd, .. })) = at.map(|i| (i, &self.run.flow.steps[i].act)) {
            if lines.len() >= 10 {
                break;
            }
            // One that uses what a later step gives cannot be shown yet.
            match self.vet(argv, cwd) {
                Ok(command) if command.changes => lines.push(command.line),
                Ok(_) => {}
                Err(_) => break,
            }
            at = self.run.flow.after(i, &self.run.flow.steps[i].next);
        }
        if !lines.is_empty() {
            text = format!("{}{}Runs:\n{}", text.trim_end(), if text.trim().is_empty() { "" } else { "\n\n" }, lines.join("\n"));
        }
        self.yes("approve", &title, &text)?;
        self.granted = lines;
        Ok(note("You said yes"))
    }

    fn choose(&mut self, kind: &str, title: &str, detail: &str, options: Vec<String>) -> Result<usize, Halt> {
        let (title, detail) = (self.hide(title), self.hide(detail));
        self.control.take();
        self.wait_for(Waiting { kind: kind.into(), title: title.clone(), detail: detail.clone(), options: options.clone(), ..Waiting::default() });
        self.host.nudge(&self.run, &title, &detail);
        let end = Instant::now() + PATIENCE_USER;
        loop {
            self.stopping()?;
            if let Some(pick) = self.control.take().and_then(|said| options.iter().position(|o| *o == said)) {
                self.go_on();
                return Ok(pick);
            }
            if Instant::now() >= end {
                return Err(Halt::Failed("nobody answered".into()));
            }
            self.host.pause(Duration::from_millis(100));
        }
    }

    fn handoff(&mut self, message: &str, signed_in: bool, text: &str) -> Result<Did, Halt> {
        let tab = self.tab()?;
        self.settle(&tab);
        let by_itself = signed_in || !text.is_empty();
        let ready = |host: &H| {
            by_itself
                && host.look(&tab, json!({"op": "signin", "text_match": text})).is_ok_and(|v| {
                    v["ready"] == true && (!signed_in || v["form"] == false) && (text.is_empty() || v["found"] == true)
                })
        };
        if ready(self.host) {
            return Ok(note("Nothing to do: you are already there"));
        }
        self.control.take();
        self.wait_for(Waiting { kind: "handoff".into(), title: message.to_string(), detail: if by_itself { "It goes on by itself once you are through." } else { "Press Continue when you are done." }.into(), options: vec!["Continue".into()], ..Waiting::default() });
        self.host.hand_over(&tab, message);
        let end = Instant::now() + PATIENCE_USER;
        let mut good = 0;
        loop {
            self.stopping()?;
            good = if ready(self.host) { good + 1 } else { 0 };
            // Twice in a row: a sign-in jumps through empty pages.
            let pressed = self.control.take().is_some();
            if pressed || good >= 2 {
                self.go_on();
                self.settle(&tab);
                return Ok(note(if pressed { "You pressed Continue" } else { "You are through" }));
            }
            if Instant::now() >= end {
                return Err(Halt::Failed("nobody was there to do it".into()));
            }
            self.host.pause(Duration::from_millis(700));
        }
    }

    fn muse(&mut self, prompt: &str, show: bool) -> Result<String, Halt> {
        let (host, control, account) = (self.host, self.control, self.run.account.clone());
        // The words show while they are written.
        let drafts = Mutex::new((&mut self.run, Instant::now()));
        let reply = host.muse(&account, prompt, control, &mut |draft| {
            let Ok(mut held) = drafts.lock() else { return };
            if show && held.1.elapsed() >= Duration::from_millis(250) {
                held.1 = Instant::now();
                if let Some(visit) = held.0.trail.last_mut() {
                    visit.output = short(draft, MOST_OUTPUT);
                }
                host.publish(held.0);
            }
        });
        self.stopping()?;
        reply.map_err(Halt::Failed)
    }
}

/// What went wrong, as it is shown: from a capital letter on.
fn sentence(text: &str) -> String {
    let mut all = text.chars();
    all.next().map_or(String::new(), |c| c.to_uppercase().chain(all).collect())
}

/// A command's output in a few words; the whole of it is kept beside this.
fn gist(output: &str) -> String {
    let text = output.trim();
    let one = |v: &Value| match v {
        Value::String(s) => s.lines().next().unwrap_or("").trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(all)) => {
            // Its name says most; otherwise the first few values it has.
            if let Some(name) = ["said", "title", "name", "message"].iter().map(|k| all.get(*k).map(one).unwrap_or_default()).find(|t| !t.is_empty()) {
                return short(&name, 100);
            }
            let said: Vec<String> = all
                .iter()
                // A number to find it by says nothing to a person.
                .filter(|(k, _)| k.as_str() != "id")
                .filter_map(|(k, v)| match v {
                    Value::Bool(yes) => Some(format!("{}{}", if *yes { "" } else { "not " }, k.replace('_', " "))),
                    Value::Number(n) => Some(format!("{n} {}", k.replace('_', " "))),
                    Value::String(s) if s.starts_with("http") => None,
                    // A commit is known by its first letters.
                    Value::String(s) if s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) => Some(s[..7].to_string()),
                    v => Some(one(v)).filter(|t| !t.is_empty()),
                })
                .take(3)
                .collect();
            if said.is_empty() { "Done".into() } else { short(&said.join(", "), 100) }
        }
        Ok(Value::Array(all)) => match all.len() {
            0 => "None".into(),
            1 => "1 found".into(),
            n => format!("{n} found"),
        },
        _ if text.is_empty() => "Done".into(),
        _ => short(text.lines().next().unwrap_or(""), 100),
    }
}

fn ran(output: String, rounds: u32) -> Did {
    let said = gist(&output);
    Did { note: if rounds > 1 { format!("{said} (looked {rounds} times)") } else { said }, output: output.trim_end().to_string(), ..Did::default() }
}

/// An element in words.
fn describe(t: &Target) -> String {
    let mut out = if t.text.is_empty() { t.selector.clone() } else { format!("“{}”", short(&t.text, 80)) };
    let tag = match (t.tag.as_str(), t.role.as_str()) {
        ("a", _) | (_, "link") => " (link)",
        ("button", _) | (_, "button") => " (button)",
        ("input" | "textarea", _) => " (field)",
        ("select", _) => " (list)",
        _ => "",
    };
    out.push_str(tag);
    if !t.near.is_empty() {
        out.push_str(&format!(", near “{}”", short(&t.near, 60)));
    }
    out
}

/// The new target, but texts that use {{…}} stay as they were written.
fn keep_templates(was: &Target, now: &Target) -> Target {
    let pick = |old: &String, new: &String| if old.contains("{{") { old.clone() } else { new.clone() };
    Target {
        selector: pick(&was.selector, &now.selector),
        text: pick(&was.text, &now.text),
        href: pick(&was.href, &now.href),
        near: pick(&was.near, &now.near),
        ..now.clone()
    }
}
