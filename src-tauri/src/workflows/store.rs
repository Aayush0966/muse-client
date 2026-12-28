// Where workflows and their runs are kept: plain JSON files in the app's data
// folder, one per workflow, with the versions before each save beside it and
// the last runs in their own folder.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::engine::{Run, Status};
use super::model::{Workflow, slug};

/// Bundled with the app, copied in once each (like the skills).
#[cfg(test)]
pub const LIBRARY: &[(&str, &str)] = &[
    ("check-pr", include_str!("../../library/workflows/check-pr.json")),
    ("merge-release", include_str!("../../library/workflows/merge-release.json")),
    ("mst-check", include_str!("../../library/workflows/mst-check.json")),
    ("mail-check", include_str!("../../library/workflows/mail-check.json")),
    ("deploy", include_str!("../../library/workflows/deploy.json")),
];

const KEEP_RUNS: usize = 100;
const KEEP_VERSIONS: usize = 20;

pub struct Store {
    root: PathBuf,
}

/// A run in the list, without its results.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Line {
    pub id: String,
    pub workflow: String,
    pub name: String,
    pub by: String,
    pub status: Status,
    pub started: u64,
    pub ended: u64,
    pub message: String,
    pub inputs: super::model::Vars,
    /// How each step went, in order.
    pub steps: Vec<Status>,
}

impl From<&Run> for Line {
    fn from(run: &Run) -> Line {
        Line {
            id: run.id.clone(),
            workflow: run.workflow.clone(),
            name: run.name.clone(),
            by: run.by.clone(),
            status: run.status,
            started: run.started,
            ended: run.ended,
            message: super::short(&run.message, 300),
            inputs: run.inputs.clone(),
            steps: run.trail.iter().map(|v| v.status).collect(),
        }
    }
}

/// Only names this app makes are ever joined to a path.
fn safe(id: &str) -> Result<&str, String> {
    let ok = !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok { Ok(id) } else { Err(format!("“{}” is not a name of one", super::short(id, 40))) }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        // Runs hold what was read from pages: for this user only.
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    entries.filter(|p| p.extension().is_some_and(|e| e == "json")).collect()
}

impl Store {
    pub fn new(root: PathBuf) -> Store {
        Store { root }
    }

    fn flows(&self) -> PathBuf {
        self.root.join("saved")
    }
    fn runs_dir(&self) -> PathBuf {
        self.root.join("runs")
    }
    fn versions_dir(&self, id: &str) -> PathBuf {
        self.root.join("versions").join(id)
    }
    /// An empty folder for programs that need no files.
    pub fn empty_dir(&self) -> Result<PathBuf, String> {
        let dir = self.root.join("empty");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    /// Copy in bundled workflows that are new, and renew the ones the user
    /// never changed. One the user deleted stays deleted.
    #[cfg(test)]
    pub fn seed(&self) {
        let list = self.root.join("seeded.json");
        let mut seeded: Vec<String> = read(&list).unwrap_or_default();
        for (id, text) in LIBRARY {
            let Ok(flow) = serde_json::from_str::<Workflow>(text) else { continue };
            let have = self.get(id).ok();
            let renew = have.as_ref().is_some_and(|h| h.made_by == "app" && (&h.steps, &h.inputs, &h.about, &h.name) != (&flow.steps, &flow.inputs, &flow.about, &flow.name));
            if (have.is_none() && !seeded.iter().any(|s| s == id)) || renew {
                let fresh = Workflow { id: id.to_string(), made_by: "app".into(), version: have.map_or(1, |h| h.version + 1), updated_at: super::now_ms() / 1000, ..flow };
                let _ = write(&self.flows().join(format!("{id}.json")), &serde_json::to_string_pretty(&fresh).unwrap_or_default());
            }
            if !seeded.iter().any(|s| s == id) {
                seeded.push(id.to_string());
            }
        }
        let _ = write(&list, &serde_json::to_string(&seeded).unwrap_or_default());
    }

    pub fn list(&self) -> Vec<Workflow> {
        let mut all: Vec<Workflow> = files(&self.flows()).iter().filter_map(|p| read(p)).collect();
        // Leave old bundled files intact for version history and existing runs.
        all.retain(|flow| flow.made_by != "app");
        all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        all
    }

    pub fn get(&self, id: &str) -> Result<Workflow, String> {
        read(&self.flows().join(format!("{}.json", safe(id)?))).ok_or_else(|| format!("there is no workflow “{id}”"))
    }

    /// Save it as the next version. A new one (no id) gets an id from its name.
    pub fn save(&self, mut flow: Workflow, by: &str, note: &str) -> Result<Workflow, String> {
        flow.name = super::short(flow.name.trim(), 80);
        if flow.id.is_empty() {
            let base = slug(&flow.name);
            flow.id = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| self.get(id).is_err()).unwrap_or(base);
        }
        safe(&flow.id)?;
        let path = self.flows().join(format!("{}.json", flow.id));
        if let Ok(old) = self.get(&flow.id) {
            if (&old.name, &old.about, &old.inputs, &old.steps) == (&flow.name, &flow.about, &flow.inputs, &flow.steps) {
                return Ok(old);
            }
            let versions = self.versions_dir(&flow.id);
            write(&versions.join(format!("{}.json", old.version)), &serde_json::to_string(&old).map_err(|e| e.to_string())?)?;
            let mut kept: Vec<u32> = files(&versions).iter().filter_map(|p| p.file_stem()?.to_str()?.parse().ok()).collect();
            kept.sort_unstable();
            for old in kept.iter().rev().skip(KEEP_VERSIONS) {
                let _ = std::fs::remove_file(versions.join(format!("{old}.json")));
            }
            flow.version = old.version + 1;
        } else {
            flow.version = flow.version.max(1);
        }
        (flow.made_by, flow.note, flow.updated_at) = (by.to_string(), super::short(note, 200), super::now_ms() / 1000);
        write(&path, &serde_json::to_string_pretty(&flow).map_err(|e| e.to_string())?)?;
        Ok(flow)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let flow = self.get(id)?;
        // Its last version stays with the others, so it can be put back.
        write(&self.versions_dir(id).join(format!("{}.json", flow.version)), &serde_json::to_string(&flow).map_err(|e| e.to_string())?)?;
        std::fs::remove_file(self.flows().join(format!("{id}.json"))).map_err(|e| e.to_string())
    }

    /// The versions before the one in use, newest first.
    pub fn versions(&self, id: &str) -> Result<Vec<Workflow>, String> {
        let mut all: Vec<Workflow> = files(&self.versions_dir(safe(id)?)).iter().filter_map(|p| read(p)).collect();
        all.sort_by_key(|f| std::cmp::Reverse(f.version));
        Ok(all)
    }

    pub fn save_run(&self, run: &Run) -> Result<(), String> {
        write(&self.runs_dir().join(format!("{}.json", safe(&run.id)?)), &serde_json::to_string(run).map_err(|e| e.to_string())?)
    }

    pub fn run(&self, id: &str) -> Result<Run, String> {
        read(&self.runs_dir().join(format!("{}.json", safe(id)?))).ok_or_else(|| "that run is gone".to_string())
    }

    /// Runs, newest first, of one workflow or all.
    pub fn runs(&self, workflow: Option<&str>) -> Vec<Line> {
        let mut all: Vec<Line> = files(&self.runs_dir())
            .iter()
            .filter_map(|p| read::<Run>(p))
            .filter(|r| workflow.is_none_or(|w| r.workflow == w))
            .map(|r| Line::from(&r))
            .collect();
        all.sort_by_key(|r| std::cmp::Reverse((r.started, r.id.clone())));
        all
    }

    /// At start: runs cut off when the app closed are over, and old ones go.
    pub fn tidy(&self) {
        for (i, line) in self.runs(None).iter().enumerate() {
            if i >= KEEP_RUNS {
                let _ = std::fs::remove_file(self.runs_dir().join(format!("{}.json", line.id)));
            } else if !line.status.over() {
                self.cut_off(&line.id, "The app was closed while it ran");
            }
        }
    }

    /// A run that ended without saying so.
    pub fn cut_off(&self, id: &str, why: &str) {
        let Ok(mut run) = self.run(id) else { return };
        (run.status, run.message, run.waiting, run.tab) = (Status::Stopped, why.into(), None, None);
        run.ended = run.trail.last().map_or(run.started, |v| v.ended.max(v.started));
        if let Some(last) = run.trail.last_mut().filter(|v| v.ended == 0) {
            (last.status, last.ended) = (Status::Stopped, run.ended);
        }
        let _ = self.save_run(&run);
    }
}

/// Muse's JSON as a workflow, saying what is wrong in words it can act on.
pub fn parse(value: &Value) -> Result<Workflow, String> {
    let value = match value {
        Value::String(text) => super::ask::json(text).ok_or("the workflow is not valid JSON")?,
        other => other.clone(),
    };
    serde_json::from_value(value).map_err(|e| format!("the workflow does not fit the format: {e}"))
}

#[cfg(test)]
mod tests {
    use super::super::model::problems;
    use super::*;

    fn store() -> Store {
        let dir = std::env::temp_dir().join(format!("muse-workflows-{}-{}", std::process::id(), crate::gateway::conn::request_id()));
        Store::new(dir)
    }

    #[test]
    fn every_bundled_workflow_can_run() {
        for (id, text) in LIBRARY {
            let flow: Workflow = serde_json::from_str(text).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(problems(&flow), vec![], "{id}");
            assert!(!flow.about.is_empty() && flow.steps.iter().all(|s| !s.title.is_empty()), "{id}: say what it does");
        }
    }

    #[test]
    fn versions_go_up_and_come_back() {
        let store = store();
        store.seed();
        assert!(store.list().is_empty());
        let first = store.get("check-pr").unwrap();
        let edited = store.save(Workflow { about: "Mine".into(), ..first.clone() }, "you", "words").unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!((edited.version, edited.made_by.as_str()), (first.version + 1, "you"));
        assert_eq!(store.versions("check-pr").unwrap()[0].about, first.about);
        // Saving the same again is not a new version.
        assert_eq!(store.save(edited.clone(), "you", "").unwrap().version, edited.version);
        // The user's own stays; a deleted one does not come back.
        store.delete("deploy").unwrap();
        store.seed();
        assert_eq!(store.get("check-pr").unwrap().about, "Mine");
        assert!(store.get("deploy").is_err() && store.get("../agents").is_err());
        let copy = store.save(Workflow { id: String::new(), ..first }, "you", "").unwrap();
        assert_ne!(copy.id, "check-pr");
        let _ = std::fs::remove_dir_all(&store.root);
    }

    #[test]
    fn a_run_cut_off_is_over_at_the_next_start() {
        let store = store();
        store.save_run(&Run { id: "r1".into(), started: 5, status: Status::Waiting, ..Run::default() }).unwrap();
        store.tidy();
        assert_eq!(store.runs(None)[0].status, Status::Stopped);
        let _ = std::fs::remove_dir_all(&store.root);
    }
}
