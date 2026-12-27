// The real runner against a pretend computer: pages, programs, the user and
// Muse all answer from a list, and what was asked of them is kept.
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use super::engine::{Control, Host, Run, Runner, Status, Vetted};
use super::model::{OnError, Target, Vars, Workflow, problems, take_inputs};

#[derive(Default)]
struct Fake {
    /// What `locate` finds, one after the other; the last one stays.
    finds: Mutex<VecDeque<Value>>,
    /// Program output by a word in its line, one after the other; the last stays.
    prints: Mutex<Vec<(&'static str, VecDeque<Result<String, String>>)>>,
    /// The user's yes and no; none left is yes.
    yes: Mutex<VecDeque<bool>>,
    muse: Mutex<VecDeque<Result<String, String>>>,
    /// Everything done, in order.
    did: Mutex<Vec<String>>,
    asked: Mutex<Vec<(String, String)>>,
    healed: Mutex<Vec<Target>>,
    /// Every published run snapshot: (run status, last step title, last step note, last step status).
    published: Mutex<Vec<(Status, String, String, Status)>>,
    /// What to answer when a run waits for a choice.
    choice: Mutex<VecDeque<&'static str>>,
    signed_in: Mutex<bool>,
}

impl Fake {
    fn prints(self, word: &'static str, outputs: &[&str]) -> Self {
        self.prints.lock().unwrap().push((word, outputs.iter().map(|o| if let Some(e) = o.strip_prefix("ERR ") { Err(e.to_string()) } else { Ok(o.to_string()) }).collect()));
        self
    }
    fn log(&self, text: String) {
        self.did.lock().unwrap().push(text);
    }
    fn did(&self) -> Vec<String> {
        self.did.lock().unwrap().clone()
    }
}

/// The run being watched, so a choice can be given as the user would.
struct Watched<'a>(&'a Fake, &'a Control);

impl Host for Watched<'_> {
    fn publish(&self, run: &Run) {
        if let Some(last) = run.trail.last() {
            self.0.published.lock().unwrap().push((run.status, last.title.clone(), last.note.clone(), last.status));
        }
        let choosing = run.waiting.as_ref().is_some_and(|w| w.approval.is_none() && !w.options.is_empty());
        if choosing {
            if let Some(pick) = self.0.choice.lock().unwrap().pop_front() {
                self.1.answer(pick.into());
            }
        }
    }
    fn open(&self, _: &str, url: &str) -> Result<String, String> {
        self.0.log(format!("open {url}"));
        Ok("page-1".into())
    }
    fn close(&self, tab: &str) {
        self.0.log(format!("close {tab}"));
    }
    fn tabs(&self, _: &str) -> Vec<String> {
        vec!["page-1".into()]
    }
    fn act(&self, _: &str, data: Value, _: &'static str) -> Result<Value, String> {
        self.0.log(format!("{} {} {}", data["op"].as_str().unwrap(), data["selector"].as_str().unwrap_or(""), data["text"].as_str().unwrap_or("")).trim().into());
        Ok(json!({"text": "Page words", "title": "Page", "clicked": {"text": "it"}}))
    }
    fn look(&self, _: &str, data: Value) -> Result<Value, String> {
        Ok(match data["op"].as_str().unwrap() {
            "locate" => {
                let mut finds = self.0.finds.lock().unwrap();
                if finds.len() > 1 { finds.pop_front().unwrap() } else { finds.front().cloned().unwrap_or(json!({"at": null, "others": []})) }
            }
            "signin" => json!({"ready": true, "form": !*self.0.signed_in.lock().unwrap(), "found": true}),
            _ => json!({"ready": true, "url": "https://a.test/x", "title": "Page", "text_len": 5, "satisfied": true}),
        })
    }
    fn taken(&self, _: &str) -> bool {
        false
    }
    fn hand_over(&self, _: &str, message: &str) {
        self.0.log(format!("hand over: {message}"));
        *self.0.signed_in.lock().unwrap() = true;
    }
    fn vet(&self, argv: &[String], _: &str) -> Result<Vetted, String> {
        let line = format!("$ {}", argv.join(" "));
        let changes = ["-X PUT", "-X POST", "rm "].iter().any(|w| line.contains(w));
        Ok(Vetted { argv: argv.to_vec(), cwd: PathBuf::from("/"), line, changes, destructive: false })
    }
    fn command(&self, command: &Vetted, _: u32, _: &Control) -> Result<String, String> {
        self.0.log(command.line.clone());
        let mut prints = self.0.prints.lock().unwrap();
        let (_, outputs) = prints.iter_mut().find(|(word, _)| command.line.contains(word)).unwrap_or_else(|| panic!("nothing prints for {}", command.line));
        if outputs.len() > 1 { outputs.pop_front().unwrap() } else { outputs[0].clone() }
    }
    fn ask(&self, _: &str, title: &str, detail: &str, _: &Control, at: &mut dyn FnMut(u64)) -> Result<bool, String> {
        at(7);
        self.0.asked.lock().unwrap().push((title.into(), detail.into()));
        Ok(self.0.yes.lock().unwrap().pop_front().unwrap_or(true))
    }
    fn nudge(&self, _: &Run, _: &str, _: &str) {}
    fn muse(&self, _: &str, prompt: &str, _: &Control, draft: &mut (dyn FnMut(&str) + Send)) -> Result<String, String> {
        draft("wri");
        self.0.log(format!("muse: {}", prompt.lines().next().unwrap()));
        self.0.muse.lock().unwrap().pop_front().unwrap_or(Err("this Muse is not signed in".into()))
    }
    fn healed(&self, _: &str, _: &str, _: &Target, now: &Target) {
        self.0.healed.lock().unwrap().push(now.clone());
    }
    fn today(&self) -> String {
        "2026-01-02".into()
    }
    fn pause(&self, _: Duration) {
        std::thread::sleep(Duration::from_millis(1));
    }
    fn patience(&self) -> Duration {
        Duration::from_millis(30)
    }
}

fn play(fake: &Fake, flow: Workflow, given: &[(&str, &str)]) -> Run {
    assert_eq!(problems(&flow), vec![]);
    let given: Vars = given.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let inputs = take_inputs(&flow, &given).unwrap();
    let control = Control::default();
    let run = Run { id: "r".into(), account: "a".into(), flow, ..Run::default() };
    Runner::new(&Watched(fake, &control), &control, run, inputs).go(0)
}

fn flow(steps: Value, inputs: Value) -> Workflow {
    serde_json::from_value(json!({"name": "Test", "steps": steps, "inputs": inputs})).unwrap()
}

fn bundled(id: &str) -> Workflow {
    serde_json::from_str(super::store::LIBRARY.iter().find(|(i, _)| *i == id).unwrap().1).unwrap()
}

fn path(run: &Run) -> Vec<&str> {
    run.trail.iter().map(|v| v.step.as_str()).collect()
}

const PR: &str = r#"{"title":"Fix it","state":"open","draft":false,"merged":false,"author":"sam","base":"main","head":"fix","sha":"abc","additions":3,"deletions":1,"changed_files":1,"body":"","url":"u"}"#;
const GREEN: &str = r#"{"said":"Its one check did not fail","failed":"","waiting":""}"#;

#[test]
fn a_good_pull_request_is_ready_and_nothing_is_asked() {
    let fake = Fake::default()
        .prints("mergeable_state", &[r#"{"state":"unknown"}"#, r#"{"state":"clean"}"#])
        .prints("check-runs", &[GREEN]).prints("/files", &["modified a.rs"]).prints("pulls/3", &[PR]);
    *fake.muse.lock().unwrap() = [Ok("Fixes a thing. No problems.".into()), Ok(r#"{"choice":"Ready","why":"Small and safe"}"#.into())].into();
    let run = play(&fake, bundled("check-pr"), &[("repo", "a/b"), ("pr", "3")]);
    assert_eq!((run.status, run.message.as_str()), (Status::Done, "Ready to merge: Fix it\n\nFixes a thing. No problems."), "{:?}", run.trail);
    assert_eq!(path(&run), ["info", "open", "checks", "merge", "files", "gate", "review", "verdict", "ready"]);
    assert!(fake.asked.lock().unwrap().is_empty());
    assert_eq!(run.trail[7].note, "Small and safe");
    // The trail is for reading, not raw output.
    assert_eq!([&run.trail[0].note, &run.trail[1].note, &run.trail[3].note], ["Fix it", "Nothing in the way", "clean (looked 2 times)"]);
}

#[test]
fn failing_checks_end_it_without_muse_and_without_muse_the_user_decides() {
    let failing = Fake::default()
        .prints("mergeable_state", &[r#"{"state":"clean"}"#]).prints("check-runs", &[r#"{"said":"Checks that failed on it: build","failed":"build","waiting":""}"#]).prints("/files", &["x"]).prints("pulls/3", &[PR]);
    let run = play(&failing, bundled("check-pr"), &[("repo", "a/b"), ("pr", "3")]);
    assert_eq!(run.message, "Not ready: checks failed on Fix it: build");

    let alone = Fake::default().prints("mergeable_state", &[r#"{"state":"clean"}"#]).prints("check-runs", &[GREEN]).prints("/files", &["x"]).prints("pulls/3", &[PR]);
    alone.choice.lock().unwrap().push_back("Needs work");
    let run = play(&alone, bundled("check-pr"), &[("repo", "a/b"), ("pr", "3")]);
    assert_eq!((run.trail[6].status, path(&run).last().copied()), (Status::Skipped, Some("work")));
    assert_eq!(run.trail[7].note, "You chose “Needs work”");
}

fn merging() -> Fake {
    Fake::default()
        .prints("-X PUT", &["Pull Request successfully merged"]).prints("-X POST", &["https://r"])
        .prints("merge_commit_sha", &[r#"{"merged":false,"sha":null}"#, r#"{"merged":true,"sha":"def"}"#])
        .prints("check-runs", &[GREEN]).prints("matching-refs", &["[]"]).prints("releases/latest", &["v1"]).prints("compare/v1...def", &["Fix it"]).prints("pulls/3", &[PR])
}

#[test]
fn merging_and_releasing_ask_once_each_with_the_exact_line() {
    let fake = merging();
    fake.muse.lock().unwrap().push_back(Ok("- Fixed it".into()));
    let run = play(&fake, bundled("merge-release"), &[("repo", "a/b"), ("pr", "3"), ("tag", "v2")]);
    assert_eq!(run.message, "Merged “Fix it” and published v2: https://r", "{:?}", run.trail);
    let asked = fake.asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].1.ends_with("Runs:\n$ gh api -X PUT repos/a/b/pulls/3/merge -f merge_method=squash -f sha=abc --jq .message"));
    assert!(asked[1].0 == "Publish v2 of a/b?" && asked[1].1.contains("body=- Fixed it"));
}

#[test]
fn a_no_changes_nothing() {
    let fake = merging();
    fake.yes.lock().unwrap().push_back(false);
    let run = play(&fake, bundled("merge-release"), &[("repo", "a/b"), ("pr", "3")]);
    assert_eq!((run.status, run.message.as_str()), (Status::Stopped, "You said no"));
    assert!(fake.asked.lock().unwrap()[0].1.contains("Its one check did not fail"));
    assert!(!fake.did().iter().any(|d| d.contains("-X PUT")));
}

#[test]
fn a_no_is_never_skipped_over() {
    let fake = merging();
    fake.yes.lock().unwrap().push_back(false);
    let mut flow = bundled("merge-release");
    for step in &mut flow.steps {
        step.on_error = OnError::Skip;
    }
    let run = play(&fake, flow, &[("repo", "a/b"), ("pr", "3")]);
    assert_eq!((run.status, run.message.as_str()), (Status::Stopped, "You said no"));
    assert!(!fake.did().iter().any(|d| d.contains("-X PUT")));
}

#[test]
fn a_changing_command_without_a_yes_before_it_asks_by_itself() {
    // The yes covered another line, and a step came between.
    let steps = json!([
        {"id": "yes", "kind": "approve", "message": "Go?"},
        {"id": "a", "kind": "command", "argv": ["rm", "one"]},
        {"id": "look", "kind": "command", "argv": ["ls"], "save": "name"},
        {"id": "b", "kind": "command", "argv": ["rm", "{{name}}"]}
    ]);
    let fake = Fake::default().prints("rm", &[""]).prints("ls", &["two"]);
    let run = play(&fake, flow(steps, json!([])), &[]);
    assert_eq!((run.status, run.message.as_str()), (Status::Done, "two"));
    let asked = fake.asked.lock().unwrap();
    assert_eq!(asked.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["Go?", "Run this command?"]);
    assert!(asked[0].1.contains("$ rm one") && !asked[0].1.contains("two") && asked[1].1.contains("$ rm two"));
}

#[test]
fn a_value_cannot_become_an_option() {
    let steps = json!([{"id": "look", "kind": "command", "argv": ["ls"], "save": "name"}, {"id": "b", "kind": "command", "argv": ["cat", "{{name}}"]}]);
    let fake = Fake::default().prints("ls", &["--output=/x"]).prints("cat", &[""]);
    let run = play(&fake, flow(steps, json!([])), &[]);
    assert!(run.message.contains("cannot be an argument") && fake.did().len() == 1);
}

#[test]
fn deploy_waits_for_its_own_run_and_says_what_failed() {
    let deploy = |end: &'static str| {
        Fake::default()
            .prints("-X POST", &[""]).prints("commits/main/check", &[GREEN]).prints("check-runs", &[GREEN])
            .prints("commits/main", &[r#"{"sha":"abc","short":"abc","message":"Fix","author":"sam"}"#])
            .prints("event=workflow_dispatch", &[r#"{"id":5,"url":"u"}"#, r#"{"id":9,"url":"u9"}"#])
            .prints("runs?per_page=1", &[r#"{"id":5,"status":"completed"}"#])
            .prints("runs/9/jobs", &["build: Compile"]).prints("runs/9", &[end])
            .prints("curl", &["200"])
    };
    let given = [("repo", "a/b"), ("workflow", "d.yml"), ("health", "https://a.test")];
    let good = deploy(r#"{"status":"completed","conclusion":"success"}"#);
    // The waits between checks are real seconds: keep them short here.
    let quick = || {
        let mut f = bundled("deploy");
        for step in &mut f.steps {
            if let super::model::Act::Command { until: Some(until), .. } = &mut step.act {
                until.every = 1;
            }
        }
        f
    };
    let run = play(&good, quick(), &given);
    assert_eq!(run.message, "Deployed abc Fix. https://a.test answers.\nu9", "{:?}", run.trail);
    let run = play(&deploy(r#"{"status":"completed","conclusion":"failure"}"#), quick(), &given[..2]);
    assert_eq!((run.status, run.message.as_str()), (Status::Failed, "The deploy ended with failure.\nbuild: Compile\nu9"));
}

#[test]
fn a_sign_in_is_the_users_and_only_when_needed() {
    let flow = || bundled("mail-check");
    let answers = || [Ok("Sam: call back".into()), Ok(r#"{"choice":"Something does","why":""}"#.into())].into();
    let out = Fake::default();
    *out.muse.lock().unwrap() = answers();
    let run = play(&out, flow(), &[]);
    assert_eq!((run.status, run.message.as_str()), (Status::Done, "Sam: call back"), "{:?}", run.trail);
    assert!(out.did().contains(&"hand over: Sign in to your mail".to_string()) && out.did().last().unwrap() == "close page-1");
    let signed_in = Fake::default();
    *signed_in.signed_in.lock().unwrap() = true;
    *signed_in.muse.lock().unwrap() = answers();
    play(&signed_in, flow(), &[]);
    assert!(!signed_in.did().iter().any(|d| d.starts_with("hand over")));
}

fn clicking() -> Workflow {
    flow(json!([{"id": "o", "kind": "open", "url": "https://a.test"}, {"id": "c", "kind": "click", "target": {"selector": "#save", "text": "Save changes", "tag": "button"}}]), json!([]))
}

fn moved() -> Value {
    json!({"at": null, "others": [{"selector": "#store", "text": "Save changes", "tag": "button"}, {"selector": "#x", "text": "Cancel", "tag": "button"}]})
}

#[test]
fn a_moved_button_is_used_only_after_a_yes_and_kept() {
    let fake = Fake::default();
    fake.finds.lock().unwrap().push_back(moved());
    let run = play(&fake, clicking(), &[]);
    assert_eq!(run.status, Status::Done, "{:?}", run.trail);
    assert!(fake.asked.lock().unwrap()[0].0.contains("Is this still “Save changes”?"));
    assert!(fake.did().contains(&"click #store".to_string()) && fake.healed.lock().unwrap()[0].selector == "#store");

    let no = Fake::default();
    no.finds.lock().unwrap().push_back(moved());
    no.yes.lock().unwrap().push_back(false);
    no.choice.lock().unwrap().push_back("Skip this step");
    let run = play(&no, clicking(), &[]);
    assert_eq!((run.status, run.trail[1].status), (Status::Done, Status::Skipped));
    assert!(!no.did().iter().any(|d| d.starts_with("click")) && no.healed.lock().unwrap().is_empty());
}

#[test]
fn a_lost_button_is_looked_for_by_muse_and_still_asked_about() {
    let fake = Fake::default();
    fake.finds.lock().unwrap().push_back(json!({"at": null, "others": [{"selector": "#k", "text": "Keep", "tag": "a"}, {"selector": "#x", "text": "Cancel", "tag": "a"}]}));
    fake.muse.lock().unwrap().push_back(Ok(r#"{"index": 0}"#.into()));
    play(&fake, clicking(), &[]);
    assert_eq!(fake.asked.lock().unwrap().len(), 1);
    assert!(fake.did().contains(&"click #k".to_string()));

    // Muse has no idea: the user puts it right and tries again.
    let stuck = Fake::default();
    *stuck.finds.lock().unwrap() = [json!({"at": null, "others": []}); 1].into();
    stuck.choice.lock().unwrap().push_back("Stop");
    let run = play(&stuck, clicking(), &[]);
    assert_eq!((run.status, run.message.as_str()), (Status::Failed, "“Save changes” is not on the page"));
}

#[test]
fn a_secret_is_typed_and_written_nowhere() {
    let secret = json!([{"name": "code", "label": "Code", "kind": "secret", "required": true}]);
    let steps = json!([{"id": "o", "kind": "open", "url": "https://a.test"}, {"id": "t", "kind": "type", "target": {"selector": "#c", "text": "Code", "tag": "input"}, "text": "{{code}}"}]);
    let fake = Fake::default();
    fake.finds.lock().unwrap().push_back(json!({"at": {"selector": "#c", "text": "Code", "tag": "input"}, "others": []}));
    let run = play(&fake, flow(steps, secret.clone()), &[("code", "hunter22")]);
    assert!(fake.did().contains(&"type #c hunter22".to_string()));
    assert!(!serde_json::to_string(&run).unwrap().contains("hunter22"));
    // Anywhere else, it cannot even be saved.
    let leak = flow(json!([{"id": "w", "kind": "write", "prompt": "say {{code}}"}]), secret);
    assert!(problems(&leak).iter().any(|p| p.text.contains("only be typed")));
}

#[test]
fn a_circle_ends_and_stop_stops() {
    let circle = json!([{"id": "a", "kind": "check", "next": "a", "branches": [{"left": "1", "op": "is", "right": "2", "next": "end"}]}]);
    let run = play(&Fake::default(), flow(circle.clone(), json!([])), &[]);
    assert!(run.status == Status::Failed && run.message.contains("circle"));
    let control = Control::default();
    control.stop();
    let fake = Fake::default();
    let run = Runner::new(&Watched(&fake, &control), &control, Run { flow: flow(circle, json!([])), ..Run::default() }, Vars::new()).go(0);
    assert_eq!((run.status, run.trail.len()), (Status::Stopped, 0));
}

#[test]
fn plain_words_pick_a_workflow_without_muse() {
    let flows: Vec<Workflow> = super::store::LIBRARY.iter().map(|(_, t)| serde_json::from_str(t).unwrap()).collect();
    let picked = super::pick_plainly("Check pull request #14 in Aayu/Muse-Client please", &flows).unwrap();
    assert_eq!((picked.id.as_str(), picked.inputs["repo"].as_str(), picked.inputs["pr"].as_str()), ("check-pr", "Aayu/Muse-Client", "14"));
    assert!(super::pick_plainly("check mst", &flows).is_some_and(|p| p.id == "mst-check"));
    assert!(super::pick_plainly("anything new from school?", &flows).is_none());
}

#[test]
fn live_progress_is_published_step_by_step_without_secrets() {
    // Discord-shaped: approve, search by typing, type a secret, finish.
    let inputs = json!([
        {"name": "friend", "label": "Friend", "kind": "text", "required": true},
        {"name": "code", "label": "Code", "kind": "secret", "required": true}
    ]);
    let steps = json!([
        {"id": "yes", "kind": "approve", "title": "Send this message to {{friend}}?", "message": "Send?"},
        {"id": "search", "kind": "app_type", "app": "vesktop", "title": "Search for {{friend}}", "text": "{{friend}}"},
        {"id": "secret", "kind": "app_type", "app": "vesktop", "title": "Type the code", "text": "{{code}}"},
        {"id": "done", "kind": "finish", "message": "Sent"}
    ]);
    let fake = Fake::default();
    let run = play(&fake, flow(steps, inputs), &[("friend", "El"), ("code", "hunter22")]);
    // Desktop steps fail against the pretend computer (no desktop host), so
    // the run stops at search — but every live snapshot before that counts.
    let seen = fake.published.lock().unwrap().clone();
    assert!(seen.iter().all(|(_, t, n, _)| !t.contains("{{") && !t.contains("hunter22") && !n.contains("hunter22")), "{seen:?}");
    // Start: filled title + live doing label, before the step runs.
    assert_eq!(seen[0], (Status::Running, "Send this message to El?".into(), "Waiting for your approval…".into(), Status::Running));
    // Waiting for the user is published as its own live state.
    assert!(seen.iter().any(|(s, _, n, v)| *s == Status::Waiting && n.starts_with("Waiting for you:") && *v == Status::Waiting), "{seen:?}");
    // Next step starts with its concrete live label.
    assert!(seen.iter().any(|(s, t, n, v)| *s == Status::Running && t == "Search for El" && n == "Search for El…" && *v == Status::Running), "{seen:?}");
    // Final publish is over: no live/running state left behind.
    let last = seen.last().unwrap();
    assert!(matches!(last.0, Status::Failed | Status::Stopped) && run.waiting.is_none(), "{seen:?}");
}
