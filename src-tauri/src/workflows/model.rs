// What a workflow is: inputs, and steps that lead to one another. A workflow
// is plain JSON, so the editor, the recorder, Muse and the bundled library
// all make the same thing, and `problems` is the one judge of whether it can
// run. Values go in with {{name}}: an input, or what an earlier step saved.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MOST_STEPS: usize = 60;
const MOST_INPUTS: usize = 20;
const MOST_TEXT: usize = 8_000;
/// `next` that ends the run.
pub const END: &str = "end";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    pub about: String,
    pub inputs: Vec<Input>,
    pub steps: Vec<Step>,
    /// Goes up with every save.
    pub version: u32,
    /// "app" (bundled), "you", "recording" or "muse".
    pub made_by: String,
    /// What the last save changed, in a few words.
    pub note: String,
    /// Unix seconds.
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Input {
    pub name: String,
    pub label: String,
    pub kind: InputKind,
    pub default: String,
    pub required: bool,
    /// For a choice.
    pub options: Vec<String>,
    pub hint: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    #[default]
    Text,
    Number,
    Choice,
    /// Never written to disk or shown in a log.
    Secret,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// The name its result is kept under, for {{name}}.
    #[serde(default)]
    pub save: String,
    /// Where to go after it: a step's id, "end", or empty for the one below.
    #[serde(default)]
    pub next: String,
    #[serde(default)]
    pub on_error: OnError,
    #[serde(flatten)]
    pub act: Act,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    #[default]
    Stop,
    /// Go on without it; what it would have saved is empty.
    Skip,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Act {
    Open {
        #[serde(default)]
        url: String,
    },
    Click {
        #[serde(default)]
        target: Target,
        /// Ask before clicking: the click sends, buys, deletes…
        #[serde(default)]
        ask: bool,
    },
    Type {
        #[serde(default)]
        target: Target,
        #[serde(default)]
        text: String,
        #[serde(default)]
        submit: bool,
    },
    Select {
        #[serde(default)]
        target: Target,
        #[serde(default)]
        option: String,
    },
    Key {
        #[serde(default)]
        key: String,
    },
    /// Until the page shows (or no longer shows) something.
    Wait {
        #[serde(default)]
        text: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        gone: bool,
        #[serde(default = "wait_secs")]
        seconds: u32,
    },
    Read {
        /// Empty: the whole page.
        #[serde(default)]
        target: Target,
    },
    /// Desktop app steps: a real window (Vesktop…), by its window class.
    /// Screenshot + OCR, keyboard only — mouse hover/clicks land offset on
    /// a second monitor and hijack list selection.
    AppFocus {
        #[serde(default)]
        app: String,
    },
    AppKey {
        #[serde(default)]
        app: String,
        #[serde(default)]
        key: String,
    },
    AppType {
        #[serde(default)]
        app: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        submit: bool,
    },
    /// Screenshot the window, OCR it, keep "yes"/"no": does it show `text`?
    /// `mode`: "contains" (anywhere), "search" (the "Search <name>" field,
    /// proving whose DM is open), "title" (window title).
    AppCheck {
        #[serde(default)]
        app: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        mode: String,
    },
    /// Screenshot + OCR a list (quick switcher…), pick the exact row for
    /// `text` with Down/Enter. Group rows (commas) never match a person.
    /// No exact row: stops, listing what was shown, so the user is asked.
    AppPick {
        #[serde(default)]
        app: String,
        #[serde(default)]
        text: String,
    },
    Command {
        #[serde(default)]
        argv: Vec<String>,
        #[serde(default)]
        cwd: String,
        #[serde(default = "command_secs")]
        seconds: u32,
        /// Run again until its output passes this (a build to finish).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<Until>,
    },
    /// The first branch whose test holds; otherwise `next`.
    Check {
        #[serde(default)]
        branches: Vec<Branch>,
    },
    /// Muse picks one of the options. Unsure, or no Muse: the user picks.
    Decide {
        #[serde(default)]
        question: String,
        #[serde(default)]
        about: String,
        #[serde(default)]
        options: Vec<Choice>,
    },
    /// Muse writes something from what the run knows.
    Write {
        #[serde(default)]
        prompt: String,
    },
    /// Nothing goes on until the user says yes.
    Approve {
        #[serde(default)]
        message: String,
        #[serde(default)]
        detail: String,
    },
    /// The user does something in the page (signs in), then it goes on.
    Handoff {
        #[serde(default)]
        message: String,
        /// Goes on by itself once no sign-in form is left.
        #[serde(default)]
        signed_in: bool,
        /// Goes on by itself once the page shows this.
        #[serde(default)]
        until_text: String,
    },
    Finish {
        #[serde(default)]
        message: String,
        #[serde(default)]
        failed: bool,
    },
}

fn wait_secs() -> u32 {
    20
}
fn command_secs() -> u32 {
    60
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Until {
    #[serde(flatten)]
    pub test: Test,
    #[serde(default = "every_secs")]
    pub every: u32,
    #[serde(default = "most_secs")]
    pub up_to: u32,
}
fn every_secs() -> u32 {
    10
}
fn most_secs() -> u32 {
    1_800
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Branch {
    pub label: String,
    #[serde(flatten)]
    pub test: Test,
    pub next: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    /// When this is the right one, told to Muse.
    pub when: String,
    pub next: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Test {
    pub left: String,
    pub op: Op,
    pub right: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    #[default]
    Is,
    IsNot,
    Contains,
    Lacks,
    Empty,
    NotEmpty,
    Over,
    Under,
}

/// What an element looked like when it was recorded. The selector is tried
/// first; the rest finds the element again when the page has changed.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Target {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub selector: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tag: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub test_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub href: String,
    /// The words around it (its row, its form).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub near: String,
}

impl Target {
    pub fn is_empty(&self) -> bool {
        self.selector.is_empty() && self.text.is_empty()
    }

    fn texts(&self) -> [&str; 4] {
        [&self.selector, &self.text, &self.href, &self.near]
    }

    pub fn fill(&self, vars: &Vars) -> Result<Target, String> {
        Ok(Target {
            selector: fill(&self.selector, vars)?,
            text: fill(&self.text, vars)?,
            href: fill(&self.href, vars)?,
            near: fill(&self.near, vars)?,
            ..self.clone()
        })
    }
}

impl Act {
    pub fn kind(&self) -> &'static str {
        match self {
            Act::Open { .. } => "open",
            Act::Click { .. } => "click",
            Act::Type { .. } => "type",
            Act::Select { .. } => "select",
            Act::Key { .. } => "key",
            Act::Wait { .. } => "wait",
            Act::Read { .. } => "read",
            Act::AppFocus { .. } => "app_focus",
            Act::AppKey { .. } => "app_key",
            Act::AppType { .. } => "app_type",
            Act::AppCheck { .. } => "app_check",
            Act::AppPick { .. } => "app_pick",
            Act::Command { .. } => "command",
            Act::Check { .. } => "check",
            Act::Decide { .. } => "decide",
            Act::Write { .. } => "write",
            Act::Approve { .. } => "approve",
            Act::Handoff { .. } => "handoff",
            Act::Finish { .. } => "finish",
        }
    }

    /// Needs a page that an earlier step opened.
    pub fn on_page(&self) -> bool {
        matches!(
            self,
            Act::Click { .. } | Act::Type { .. } | Act::Select { .. } | Act::Key { .. } | Act::Wait { .. } | Act::Read { .. } | Act::Handoff { .. }
        )
    }

    /// Every text that may hold {{name}}.
    fn texts(&self) -> Vec<&str> {
        match self {
            Act::Open { url } => vec![url],
            Act::Click { target, .. } | Act::Read { target } => target.texts().to_vec(),
            Act::Type { target, text, .. } => target.texts().into_iter().chain([text.as_str()]).collect(),
            Act::Select { target, option } => target.texts().into_iter().chain([option.as_str()]).collect(),
            Act::Key { key } => vec![key],
            Act::Wait { text, url, .. } => vec![text, url],
            Act::AppFocus { app } => vec![app],
            Act::AppKey { app, key } => vec![app, key],
            Act::AppType { app, text, .. } => vec![app, text],
            Act::AppCheck { app, text, mode } => vec![app, text, mode],
            Act::AppPick { app, text } => vec![app, text],
            Act::Command { argv, cwd, until, .. } => {
                let mut all: Vec<&str> = argv.iter().map(String::as_str).chain([cwd.as_str()]).collect();
                if let Some(u) = until {
                    all.extend([u.test.left.as_str(), u.test.right.as_str()]);
                }
                all
            }
            Act::Check { branches } => branches.iter().flat_map(|b| [b.test.left.as_str(), b.test.right.as_str()]).collect(),
            Act::Decide { question, about, options } => {
                [question.as_str(), about.as_str()].into_iter().chain(options.iter().map(|o| o.when.as_str())).collect()
            }
            Act::Write { prompt } => vec![prompt],
            Act::Approve { message, detail } => vec![message, detail],
            Act::Handoff { message, until_text, .. } => vec![message, until_text],
            Act::Finish { message, .. } => vec![message],
        }
    }

    /// Where its own branches lead.
    pub fn branches(&self) -> Vec<&str> {
        match self {
            Act::Check { branches } => branches.iter().map(|b| b.next.as_str()).collect(),
            Act::Decide { options, .. } => options.iter().map(|o| o.next.as_str()).collect(),
            _ => Vec::new(),
        }
    }
}

impl Workflow {
    pub fn at(&self, id: &str) -> Option<usize> {
        self.steps.iter().position(|s| s.id == id)
    }

    /// Whether this text uses an input that must stay unseen.
    pub fn secret_in(&self, text: &str) -> bool {
        names(text).iter().any(|n| self.inputs.iter().any(|i| i.kind == InputKind::Secret && Some(i.name.as_str()) == n.split('.').next()))
    }

    /// The step after `at` when it goes to `next`. None: the run is over.
    pub fn after(&self, at: usize, next: &str) -> Option<usize> {
        match next {
            "" => (at + 1 < self.steps.len()).then_some(at + 1),
            END => None,
            id => self.at(id),
        }
    }
}

// ---------------------------------------------------------------- values ----

pub type Vars = BTreeMap<String, String>;

/// The names used in a text: "info.state" in "{{info.state}}".
fn names(text: &str) -> Vec<&str> {
    text.split("{{").skip(1).filter_map(|rest| rest.split_once("}}")).map(|(name, _)| name.trim()).collect()
}

/// Put values in. A name nobody set is an error, so a command never runs with
/// a hole in it; a field the value does not have is empty.
pub fn fill(text: &str, vars: &Vars) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        out.push_str(before);
        let Some((name, tail)) = after.split_once("}}") else {
            // Not ours: jq and Go templates also use braces.
            out.push_str("{{");
            rest = after;
            continue;
        };
        out.push_str(&look_up(name.trim(), vars)?);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn look_up(path: &str, vars: &Vars) -> Result<String, String> {
    let mut parts = path.split('.');
    let name = parts.next().unwrap_or_default();
    let value = vars.get(name).ok_or_else(|| format!("nothing is saved as “{name}” yet"))?;
    let fields: Vec<&str> = parts.collect();
    if fields.is_empty() {
        return Ok(value.trim_end_matches('\n').to_string());
    }
    let parsed: Value = serde_json::from_str(value.trim()).unwrap_or(Value::Null);
    let mut at = &parsed;
    for field in fields {
        at = match field.parse::<usize>() {
            Ok(i) if at.is_array() => &at[i],
            _ => &at[field],
        };
    }
    Ok(match at {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

impl Test {
    pub fn holds(&self, vars: &Vars) -> Result<bool, String> {
        let left = fill(&self.left, vars)?;
        let right = fill(&self.right, vars)?;
        let (l, r) = (left.trim().to_lowercase(), right.trim().to_lowercase());
        let number = |s: &str| s.replace(',', "").parse::<f64>().map_err(|_| format!("“{}” is not a number", super::short(s, 40)));
        Ok(match self.op {
            Op::Is => l == r,
            Op::IsNot => l != r,
            Op::Contains => l.contains(&r),
            Op::Lacks => !l.contains(&r),
            Op::Empty => l.is_empty() || l == "null" || l == "[]",
            Op::NotEmpty => !(l.is_empty() || l == "null" || l == "[]"),
            Op::Over => number(&l)? > number(&r)?,
            Op::Under => number(&l)? < number(&r)?,
        })
    }

    /// Read back in words, for the log.
    pub fn say(&self, vars: &Vars) -> String {
        let show = |t: &str| super::short(&fill(t, vars).unwrap_or_else(|_| t.to_string()), 60);
        let op = match self.op {
            Op::Is => "is",
            Op::IsNot => "is not",
            Op::Contains => "contains",
            Op::Lacks => "does not contain",
            Op::Empty => return format!("“{}” is empty", show(&self.left)),
            Op::NotEmpty => return format!("“{}” is not empty", show(&self.left)),
            Op::Over => "is over",
            Op::Under => "is under",
        };
        format!("“{}” {op} “{}”", show(&self.left), show(&self.right))
    }
}

/// Check what was typed for each input and fill in the defaults.
pub fn take_inputs(flow: &Workflow, given: &Vars) -> Result<Vars, String> {
    let mut out = Vars::new();
    for input in &flow.inputs {
        let raw = given.get(&input.name).map(|v| v.trim()).filter(|v| !v.is_empty()).unwrap_or(input.default.trim());
        let label = if input.label.is_empty() { &input.name } else { &input.label };
        if raw.is_empty() && input.required {
            return Err(format!("{label} is needed"));
        }
        if raw.len() > MOST_TEXT || raw.contains('\0') {
            return Err(format!("{label} is too long"));
        }
        if !raw.is_empty() {
            match input.kind {
                InputKind::Number if raw.parse::<f64>().is_err() => return Err(format!("{label} must be a number, not “{}”", super::short(raw, 30))),
                InputKind::Choice if !input.options.iter().any(|o| o == raw) => {
                    return Err(format!("{label} must be one of {}", input.options.join(", ")));
                }
                _ => {}
            }
        }
        out.insert(input.name.clone(), raw.to_string());
    }
    if let Some(extra) = given.keys().find(|k| !flow.inputs.iter().any(|i| i.name == **k)) {
        return Err(format!("there is no input named “{extra}”; it has: {}", flow.inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    Ok(out)
}

// -------------------------------------------------------------- checking ----

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Problem {
    /// The step it is about, or none.
    pub step: Option<String>,
    pub text: String,
}

pub fn is_name(name: &str) -> bool {
    name.len() <= 40 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Everything that would keep it from running. Empty: it can run.
pub fn problems(flow: &Workflow) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut say = |step: Option<&str>, text: String| out.push(Problem { step: step.map(String::from), text });
    if flow.name.trim().is_empty() {
        say(None, "Give it a name".into());
    }
    if flow.steps.is_empty() {
        say(None, "Add a first step".into());
    }
    if flow.steps.len() > MOST_STEPS || flow.inputs.len() > MOST_INPUTS {
        say(None, format!("At most {MOST_STEPS} steps and {MOST_INPUTS} inputs"));
    }
    let mut known: HashSet<&str> = HashSet::new();
    for input in &flow.inputs {
        if !is_name(&input.name) {
            say(None, format!("The input name “{}” must be lowercase letters, digits and _", input.name));
        } else if !known.insert(&input.name) {
            say(None, format!("Two inputs are named “{}”", input.name));
        }
        if input.kind == InputKind::Choice && input.options.is_empty() {
            say(None, format!("The input “{}” has no options to choose from", input.name));
        }
        if input.kind == InputKind::Secret && !input.default.is_empty() {
            say(None, format!("The secret “{}” cannot keep a value; it is asked for each time", input.name));
        }
    }
    for step in &flow.steps {
        if step.save.is_empty() {
            continue;
        }
        if !is_name(&step.save) {
            say(Some(&step.id), format!("“{}” cannot be used as a name: use lowercase letters, digits and _", step.save));
        } else if flow.inputs.iter().any(|i| i.name == step.save) {
            say(Some(&step.id), format!("“{}” is already the name of an input", step.save));
        }
        known.insert(&step.save);
    }
    known.insert("today");

    let ids: HashSet<&str> = flow.steps.iter().map(|s| s.id.as_str()).collect();
    if ids.len() != flow.steps.len() || ids.iter().any(|id| id.is_empty() || *id == END) {
        say(None, "Every step needs an id of its own".into());
    }
    let opens = flow.steps.iter().any(|s| matches!(s.act, Act::Open { .. }));
    for step in &flow.steps {
        let mut bad = |text: &str| say(Some(&step.id), text.to_string());
        for next in step.act.branches().into_iter().chain([step.next.as_str()]) {
            if !next.is_empty() && next != END && !ids.contains(next) {
                bad("It leads to a step that is gone");
            }
        }
        for text in step.act.texts() {
            if text.len() > MOST_TEXT {
                bad("A text in it is too long");
            }
            // Anywhere else it would be shown, logged or sent to Muse.
            if flow.secret_in(text) && !matches!(&step.act, Act::Type { text: typed, .. } | Act::AppType { text: typed, .. } if typed == text) {
                bad("A secret can only be typed into a page or an app");
            }
            for name in names(text) {
                let first = name.split('.').next().unwrap_or_default();
                let own = first == "output" && matches!(&step.act, Act::Command { until: Some(u), .. } if u.test.left == text || u.test.right == text);
                if !known.contains(first) && !own {
                    bad(&format!("It uses “{name}”, which no input or step gives"));
                }
            }
        }
        if step.act.on_page() && !opens {
            bad("It needs a page: add a step that opens one");
        }
        match &step.act {
            Act::Open { url } if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("{{")) => bad("Give the address of the page, starting with https://"),
            Act::Click { target, .. } | Act::Type { target, .. } | Act::Select { target, .. } if target.is_empty() => bad("Say what to use on the page: its words, or a selector"),
            Act::Key { key } if key.is_empty() => bad("Say which key to press"),
            Act::AppFocus { app } | Act::AppKey { app, .. } | Act::AppType { app, .. } | Act::AppCheck { app, .. } | Act::AppPick { app, .. } if app.trim().is_empty() => bad("Say which app window, by its class (vesktop…)"),
            Act::AppKey { key, .. } if key.trim().is_empty() => bad("Say which key to press in the app"),
            Act::AppCheck { text, mode, .. } if text.trim().is_empty() || !matches!(mode.as_str(), "" | "contains" | "search" | "title") => bad("Say what the app should show, and how to look (contains, search or title)"),
            Act::AppPick { text, .. } if text.trim().is_empty() => bad("Say which entry to pick in the app"),
            Act::Wait { text, url, .. } if text.is_empty() && url.is_empty() => bad("Say what to wait for"),
            Act::Command { argv, .. } if argv.first().is_none_or(|p| p.trim().is_empty()) => bad("Give the command to run"),
            Act::Command { argv, .. } if argv[0].contains("{{") => bad("The program itself must be fixed; only its arguments can use {{…}}"),
            Act::Check { branches } if branches.is_empty() => bad("Add a condition"),
            Act::Decide { question, .. } if question.trim().is_empty() => bad("Write the question to decide"),
            Act::Decide { options, .. } if options.len() < 2 || options.iter().any(|o| o.label.trim().is_empty()) => bad("Give at least two options, each with a name"),
            Act::Decide { options, .. } if options.iter().map(|o| o.label.trim().to_lowercase()).collect::<HashSet<_>>().len() != options.len() => bad("Two options have the same name"),
            Act::Write { prompt } if prompt.trim().is_empty() => bad("Say what to write"),
            Act::Approve { message, .. } | Act::Handoff { message, .. } if message.trim().is_empty() => bad("Write what to ask"),
            _ => {}
        }
    }
    out
}

/// A folder- and link-safe id from a name.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "workflow".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn values_go_in_and_holes_are_errors() {
        let v = vars(&[("pr", "14"), ("info", r#"{"state":"open","files":[{"name":"a.rs"}],"n":3}"#)]);
        assert_eq!(fill("PR {{pr}} is {{ info.state }}, {{info.files.0.name}}, {{info.n}}", &v).unwrap(), "PR 14 is open, a.rs, 3");
        assert_eq!(fill("{{info.missing}}|", &v).unwrap(), "|");
        assert!(fill("{{nope}}", &v).is_err());
        assert_eq!(fill("jq {a: {b", &v).unwrap(), "jq {a: {b");
        assert_eq!(fill("open {{ end", &v).unwrap(), "open {{ end");
    }

    #[test]
    fn a_value_is_never_filled_twice() {
        // Text read from a page may itself hold {{…}}: it stays text.
        let v = vars(&[("page", "{{secret}}"), ("secret", "s3cret")]);
        assert_eq!(fill("{{page}}", &v).unwrap(), "{{secret}}");
    }

    #[test]
    fn tests_compare() {
        let v = vars(&[("n", "12"), ("s", "Success")]);
        let t = |left: &str, op, right: &str| Test { left: left.into(), op, right: right.into() }.holds(&v);
        assert!(t("{{s}}", Op::Is, "success").unwrap() && t("{{n}}", Op::Over, "3").unwrap());
        assert!(!t("{{n}}", Op::Under, "3").unwrap() && t("", Op::Empty, "").unwrap() && t("[]", Op::Empty, "").unwrap());
        assert!(t("{{s}}", Op::Over, "3").is_err());
    }

    #[test]
    fn inputs_are_checked() {
        let flow = Workflow {
            inputs: vec![
                Input { name: "pr".into(), kind: InputKind::Number, required: true, ..Input::default() },
                Input { name: "how".into(), kind: InputKind::Choice, options: vec!["squash".into(), "merge".into()], default: "squash".into(), ..Input::default() },
            ],
            ..Workflow::default()
        };
        assert_eq!(take_inputs(&flow, &vars(&[("pr", " 14 ")])).unwrap(), vars(&[("pr", "14"), ("how", "squash")]));
        assert!(take_inputs(&flow, &vars(&[])).unwrap_err().contains("needed"));
        assert!(take_inputs(&flow, &vars(&[("pr", "x")])).is_err());
        assert!(take_inputs(&flow, &vars(&[("pr", "1"), ("how", "rebase")])).is_err());
        assert!(take_inputs(&flow, &vars(&[("pr", "1"), ("other", "x")])).is_err());
    }

    #[test]
    fn problems_are_found_before_a_run() {
        let step = |id: &str, act| Step { id: id.into(), title: String::new(), save: String::new(), next: String::new(), on_error: OnError::Stop, act };
        let mut flow = Workflow { name: "x".into(), steps: vec![step("a", Act::Open { url: "https://a.b".into() }), step("b", Act::Finish { message: "{{gone}}".into(), failed: false })], ..Workflow::default() };
        assert!(problems(&flow)[0].text.contains("gone"));
        flow.steps[1].act = Act::Finish { message: "ok".into(), failed: false };
        assert_eq!(problems(&flow), vec![]);
        flow.steps[0].next = "zzz".into();
        assert_eq!(problems(&flow)[0].step.as_deref(), Some("a"));
        flow.steps[0] = step("a", Act::Command { argv: vec!["{{x}}".into()], cwd: String::new(), seconds: 1, until: None });
        assert!(problems(&flow).iter().any(|p| p.text.contains("program itself")));
    }

    #[test]
    fn steps_read_as_flat_json() {
        let step: Step = serde_json::from_str(r#"{"id":"a","kind":"click","target":{"text":"Merge"}}"#).unwrap();
        assert!(matches!(&step.act, Act::Click { target, ask: false } if target.text == "Merge"));
        let back = serde_json::to_value(&step).unwrap();
        assert_eq!((back["kind"].as_str(), back["target"]["text"].as_str()), (Some("click"), Some("Merge")));
        assert_eq!(slug("  Check a PR! "), "check-a-pr");
    }

    #[test]
    fn desktop_steps_are_visual_and_checked() {
        let flow: Workflow = serde_json::from_str(
            r#"{"name":"Discord","inputs":[{"name":"friend","label":"Friend","kind":"text","default":"","required":true,"options":[],"hint":""}],
            "steps":[
              {"id":"a","kind":"app_focus","app":"vesktop"},
              {"id":"b","kind":"app_check","app":"vesktop","text":"{{friend}}","mode":"search","save":"already"},
              {"id":"c","kind":"app_pick","app":"vesktop","text":"{{friend}}"},
              {"id":"d","kind":"finish","message":"done"}]}"#,
        )
        .unwrap();
        assert_eq!(flow.steps[1].act.kind(), "app_check");
        assert_eq!(problems(&flow), vec![]);
        let mut bad = flow.clone();
        bad.steps[0].act = Act::AppFocus { app: String::new() };
        assert!(problems(&bad).iter().any(|p| p.text.contains("which app")));
    }
}
