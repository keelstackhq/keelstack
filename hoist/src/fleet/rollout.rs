//! The rollout engine (spec §18.3): wave order, health gate, stop and roll back on the first
//! failure. All side effects go through [`Host`], so tests fake subprocesses, HTTP and sleeping.

use super::model::{Cell, CellsFile, DriverKind, subst};
use std::cmp::Reverse;
use std::path::Path;
use std::time::Duration;

pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Set to the deadline when it expired and the command was killed.
    pub timed_out: Option<Duration>,
}

/// Subprocesses (argv, never a shell), health GETs and sleeping.
pub trait Host {
    /// Runs for at most `deadline`; on expiry the command is killed and `timed_out` set.
    fn run(&self, argv: &[String], dir: &Path, deadline: Duration) -> Result<Output, String>;
    /// Status and body of a GET; the error is a short description.
    fn get(&self, url: &str) -> Result<(u16, String), String>;
    fn sleep(&self, secs: u64);
}

pub struct Opts<'a> {
    pub digest: &'a str,
    /// On failure also roll back the cells of the same wave that already took the new digest.
    pub rollback_wave: bool,
    pub dir: &'a Path,
    /// The `fly` program (`HOIST_FLY` or `fly`).
    pub fly: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Deployed and healthy; the detail says how long the gate took.
    Done(String),
    /// This cell failed; `rollback` says what happened to it.
    Failed { reason: String, rollback: String },
    /// Healthy on the new digest, rolled back because a cell of its wave failed.
    WaveRolledBack(String),
    /// Never started: an earlier cell failed.
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellResult {
    pub cell: String,
    pub wave: String,
    pub state: State,
}

/// `<image>@<digest>`, or the digest alone when no `image` is set.
pub fn image_ref(file: &CellsFile, digest: &str) -> String {
    file.image
        .as_ref()
        .map_or_else(|| digest.to_string(), |i| format!("{i}@{digest}"))
}

fn fly_deploy(opts: &Opts, cell: &Cell, image: &str) -> Vec<String> {
    let f = cell.fly.as_ref().expect("validated");
    let mut v: Vec<String> = [opts.fly, "deploy", "--image", image, "--app", &f.app]
        .map(String::from)
        .into();
    if let Some(c) = &f.config {
        v.push("-c".into());
        v.push(c.clone());
    }
    v
}

pub fn deploy_argv(file: &CellsFile, opts: &Opts, cell: &Cell) -> Vec<String> {
    let image = image_ref(file, opts.digest);
    match cell.driver {
        DriverKind::Fly => fly_deploy(opts, cell, &image),
        DriverKind::Command => {
            let p = cell.command.as_ref().expect("validated");
            let vars = [
                ("image", image.as_str()),
                ("digest", opts.digest),
                ("cell", &cell.name),
            ];
            p.deploy.iter().map(|a| subst(a, &vars)).collect()
        }
    }
}

/// `previous` is what [`current_image`] found; `None` only for `command` cells without `current`.
pub fn rollback_argv(opts: &Opts, cell: &Cell, previous: Option<&str>) -> Vec<String> {
    match cell.driver {
        DriverKind::Fly => fly_deploy(opts, cell, previous.unwrap_or_default()),
        DriverKind::Command => {
            let p = cell.command.as_ref().expect("validated");
            let prev = previous.unwrap_or_default();
            let vars = [
                ("image", prev),
                ("previous", prev),
                ("digest", opts.digest),
                ("cell", cell.name.as_str()),
            ];
            p.rollback.iter().map(|a| subst(a, &vars)).collect()
        }
    }
}

fn current_argv(opts: &Opts, cell: &Cell) -> Option<Vec<String>> {
    match cell.driver {
        DriverKind::Fly => {
            let f = cell.fly.as_ref().expect("validated");
            Some(
                [opts.fly, "releases", "--app", &f.app, "--image", "--json"]
                    .map(String::from)
                    .into(),
            )
        }
        DriverKind::Command => cell
            .command
            .as_ref()
            .and_then(|p| p.current.as_ref())
            .map(|c| {
                c.iter()
                    .map(|a| subst(a, &[("cell", &cell.name)]))
                    .collect()
            }),
    }
}

/// `fly releases` lists at most this many releases, newest first, and cannot page (hardcoded in
/// flyctl, checked in v0.5.42).
const FLY_RELEASES_PAGE: usize = 25;

/// The image of the newest successful release in `fly releases --json` (flyctl's `Version`,
/// `Status`, `ImageRef`; a finished deploy is `complete`, others `pending`, `running`, `failed` or
/// `interrupted`). `Ok(None)` when no release ever succeeded: a first deploy, or a retry of one,
/// has nothing good to roll back to (a failed one may still serve). `running` is no proof of that: flyctl leaves it behind when it
/// cannot store the final status of a deploy that worked. `by_hand` ends the errors that a manual
/// deploy resolves.
fn parse_fly_release(stdout: &str, by_hand: &str) -> Result<Option<String>, String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(stdout)
        .map_err(|_| "`fly releases --json` did not print a JSON list".to_string())?;
    fn field<'a>(r: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
        keys.iter().find_map(|k| r.get(k))
    }
    let image = |r| {
        field(r, &["ImageRef", "image_ref", "imageRef"])
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
    };
    let status_in = |r, any: &[&str]| {
        field(r, &["Status", "status"])
            .and_then(|x| x.as_str())
            .is_some_and(|s| any.iter().any(|a| s.eq_ignore_ascii_case(a)))
    };
    let newest = list
        .iter()
        .filter(|r| status_in(r, &["complete", "succeeded"]))
        .filter(|r| image(r).is_some())
        // Highest version first whatever the list order; without versions, the first listed.
        .min_by_key(|r| Reverse(field(r, &["Version", "version"]).and_then(|x| x.as_u64())))
        .and_then(image);
    if let Some(i) = newest {
        return Ok(Some(i.to_string()));
    }
    if !list
        .iter()
        .all(|r| status_in(r, &["pending", "failed", "interrupted"]))
    {
        return Err(format!(
            "no successful release with an image to roll back to, but one may be live. {by_hand}"
        ));
    }
    if list.len() >= FLY_RELEASES_PAGE {
        return Err(format!(
            "the newest {FLY_RELEASES_PAGE} releases all failed; an older one may be live. {by_hand}"
        ));
    }
    Ok(None)
}

/// The previous image of a cell: `Ok(None)` when it has none or the driver has no way to ask.
fn current_image(
    file: &CellsFile,
    host: &dyn Host,
    opts: &Opts,
    cell: &Cell,
) -> Result<Option<String>, String> {
    let Some(argv) = current_argv(opts, cell) else {
        return Ok(None);
    };
    let out = run_logged(host, cell, &argv, opts.dir, false)?;
    match cell.driver {
        DriverKind::Fly => {
            let by_hand = format!(
                "When `{fly} releases --app {app} --image` shows no deploy in progress, note the \
                 image of `{fly} machine list --app {app}`, then deploy this cell once by hand \
                 (no health gate, no rollback): `{}`",
                deploy_argv(file, opts, cell).join(" "),
                fly = opts.fly,
                app = cell.fly.as_ref().expect("validated").app,
            );
            parse_fly_release(&out.stdout, &by_hand)
        }
        DriverKind::Command => out
            .stdout
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .map(|l| Some(l.to_string()))
            .ok_or_else(|| "`current` printed nothing".to_string()),
    }
}

/// Run; a non-zero exit is an error. Output of deploys goes to stderr (stdout is the report).
fn run_logged(
    host: &dyn Host,
    cell: &Cell,
    argv: &[String],
    dir: &Path,
    show: bool,
) -> Result<Output, String> {
    let out = host.run(argv, dir, cell.command_deadline())?;
    if show {
        eprint!("{}{}", out.stdout, out.stderr);
    }
    if let Some(deadline) = out.timed_out {
        return Err(format!(
            "`{}` exceeded the deadline of {deadline:?} (command_timeout_secs) and was killed",
            argv[0]
        ));
    }
    if out.code != 0 {
        return Err(format!("`{}` exited {}", argv[0], out.code));
    }
    Ok(out)
}

/// Poll the health URL until it answers 2xx (and contains the expected text), or time runs out.
/// Returns the seconds waited. Bodies are never put in the error.
pub fn gate(host: &dyn Host, cell: &Cell, digest: &str, expect_new: bool) -> Result<u64, String> {
    let want = cell
        .health_contains
        .as_ref()
        .filter(|_| expect_new)
        .map(|t| subst(t, &[("digest", digest), ("cell", &cell.name)]));
    let mut waited = 0;
    loop {
        let last = match host.get(&cell.health_url) {
            Ok((s, body)) if (200..300).contains(&s) => {
                if want.as_ref().is_none_or(|w| body.contains(w.as_str())) {
                    return Ok(waited);
                }
                "healthy but not on the new version".to_string()
            }
            Ok((s, _)) => format!("status {s}"),
            Err(e) => e,
        };
        if waited >= cell.timeout() {
            return Err(format!("not healthy after {waited}s ({last})"));
        }
        host.sleep(cell.interval());
        waited += cell.interval();
    }
}

fn roll_back(host: &dyn Host, opts: &Opts, cell: &Cell, previous: Option<&str>) -> String {
    if previous.is_none() && cell.driver == DriverKind::Fly {
        return "not possible: no successful release yet (first deploy)".into();
    }
    let argv = rollback_argv(opts, cell, previous);
    if let Err(e) = run_logged(host, cell, &argv, opts.dir, true) {
        return format!("rollback failed: {e}");
    }
    let to = previous.map_or("the previous release".to_string(), |p| p.to_string());
    match gate(host, cell, opts.digest, false) {
        Ok(_) => format!("rolled back to {to}, healthy"),
        Err(e) => format!("rolled back to {to}, but {e}"),
    }
}

/// Roll the digest over all cells. Cells after the first failure are `Skipped`; cells of
/// earlier waves keep the new digest.
pub fn rollout(file: &CellsFile, host: &dyn Host, opts: &Opts) -> Vec<CellResult> {
    let cells = file.ordered();
    let mut out: Vec<CellResult> = Vec::new();
    // (index in `out`, previous image) of the healthy cells of the wave in progress.
    let mut wave_done: Vec<(usize, &Cell, Option<String>)> = Vec::new();
    let mut failed = false;
    for cell in cells {
        let result = |state| CellResult {
            cell: cell.name.clone(),
            wave: cell.wave.clone(),
            state,
        };
        if failed {
            out.push(result(State::Skipped));
            continue;
        }
        if out.last().is_some_and(|r| r.wave != cell.wave) {
            wave_done.clear();
        }
        let previous = match current_image(file, host, opts, cell) {
            Ok(p) => p,
            Err(e) => {
                failed = true;
                let reason = format!("cannot learn the previous image, nothing deployed: {e}");
                out.push(result(State::Failed {
                    reason,
                    rollback: "not needed".into(),
                }));
                continue;
            }
        };
        let deployed = run_logged(host, cell, &deploy_argv(file, opts, cell), opts.dir, true)
            .map_err(|e| format!("deploy failed: {e}"))
            .and_then(|_| {
                gate(host, cell, opts.digest, true).map_err(|e| format!("health gate: {e}"))
            });
        match deployed {
            Ok(waited) => {
                out.push(result(State::Done(format!("healthy after {waited}s"))));
                wave_done.push((out.len() - 1, cell, previous));
            }
            Err(reason) => {
                failed = true;
                let rollback = roll_back(host, opts, cell, previous.as_deref());
                out.push(result(State::Failed { reason, rollback }));
                if opts.rollback_wave {
                    for (i, c, prev) in wave_done.drain(..).rev().collect::<Vec<_>>() {
                        let msg = roll_back(host, opts, c, prev.as_deref());
                        out[i].state = State::WaveRolledBack(msg);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    const D: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    const CELLS: &str = r#"
version = 1
image = "registry.example/app"

[[cell]]
name = "prod-a"
wave = "dedicated"
driver = "command"
health_url = "http://h/prod-a"
health_timeout_secs = 10
health_interval_secs = 5
[cell.command]
deploy = ["dep", "{cell}", "{image}"]
rollback = ["rb", "{cell}", "{image}"]
current = ["cur", "{cell}"]

[[cell]]
name = "stage"
wave = "staging"
driver = "fly"
health_url = "http://h/stage"
health_contains = "{digest}"
health_timeout_secs = 10
health_interval_secs = 5
[cell.fly]
app = "app-stage"
config = "fly.stage.toml"

[[cell]]
name = "trial-1"
wave = "trial"
driver = "command"
health_url = "http://h/trial-1"
[cell.command]
deploy = ["dep", "{cell}", "{image}"]
rollback = ["rb", "{cell}", "{image}"]
current = ["cur", "{cell}"]

[[cell]]
name = "trial-2"
wave = "trial"
driver = "command"
health_url = "http://h/trial-2"
health_timeout_secs = 10
health_interval_secs = 5
[cell.command]
deploy = ["dep", "{cell}", "{image}"]
rollback = ["rb", "{cell}", "{image}"]
current = ["cur", "{cell}"]
"#;

    #[derive(Default)]
    struct Fake {
        log: RefCell<Vec<String>>,
        /// URLs that never turn healthy.
        sick: Vec<&'static str>,
        /// A deploy of this cell exits 1.
        bad_deploy: Option<&'static str>,
        /// Health bodies by URL (default `ok`).
        bodies: HashMap<&'static str, String>,
        slept: RefCell<u64>,
        deadlines: RefCell<Vec<Duration>>,
        /// What `fly releases` prints (default: one complete release, `old`).
        releases: Option<&'static str>,
    }

    impl Host for Fake {
        fn run(&self, argv: &[String], _: &Path, t: Duration) -> Result<Output, String> {
            self.deadlines.borrow_mut().push(t);
            let line = argv.join(" ");
            self.log.borrow_mut().push(line.clone());
            let (code, stdout) = if argv[1] == "releases" {
                (
                    0,
                    self.releases
                        .unwrap_or(r#"[{"Version":1,"Status":"complete","ImageRef":"registry.example/app@sha256:old"}]"#)
                        .to_string(),
                )
            } else if argv[0] == "cur" {
                (0, format!("registry.example/app@old-{}\n", argv[1]))
            } else if argv[0] == "dep" && Some(argv[1].as_str()) == self.bad_deploy {
                (1, String::new())
            } else {
                (0, String::new())
            };
            Ok(Output {
                code,
                stdout,
                stderr: String::new(),
                timed_out: None,
            })
        }
        fn get(&self, url: &str) -> Result<(u16, String), String> {
            self.log.borrow_mut().push(format!("GET {url}"));
            if self.sick.contains(&url) {
                return Ok((503, "down".into()));
            }
            Ok((
                200,
                self.bodies.get(url).cloned().unwrap_or_else(|| "ok".into()),
            ))
        }
        fn sleep(&self, s: u64) {
            *self.slept.borrow_mut() += s;
        }
    }

    fn go(f: &Fake, rollback_wave: bool) -> Vec<CellResult> {
        let file = CellsFile::parse(CELLS, "cells.toml").unwrap();
        let opts = Opts {
            digest: D,
            rollback_wave,
            dir: Path::new("."),
            fly: "fly",
        };
        rollout(&file, f, &opts)
    }

    fn names(r: &[CellResult]) -> Vec<&str> {
        r.iter().map(|c| c.cell.as_str()).collect()
    }

    fn deploys(f: &Fake) -> Vec<String> {
        f.log
            .borrow()
            .iter()
            .filter(|l| l.starts_with("dep ") || l.contains(" deploy "))
            .cloned()
            .collect()
    }

    #[test]
    fn waves_run_in_order_not_file_order() {
        let f = Fake {
            bodies: HashMap::from([("http://h/stage", format!("running {D}"))]),
            ..Default::default()
        };
        let r = go(&f, false);
        assert_eq!(names(&r), ["stage", "trial-1", "trial-2", "prod-a"]);
        assert!(r.iter().all(|c| matches!(c.state, State::Done(_))), "{r:?}");
        let d = deploys(&f);
        assert_eq!(
            d[0],
            format!(
                "fly deploy --image registry.example/app@{D} --app app-stage -c fly.stage.toml"
            )
        );
        assert_eq!(d[1], format!("dep trial-1 registry.example/app@{D}"));
        assert_eq!(d.len(), 4);
    }

    #[test]
    fn health_gate_waits_for_the_new_digest_then_times_out() {
        let f = Fake::default(); // stage body is `ok`, never contains the digest
        let r = go(&f, false);
        assert!(
            matches!(&r[0].state, State::Failed { reason, .. } if reason.contains("not on the new version"))
        );
        assert_eq!(*f.slept.borrow(), 10, "polled until the 10s timeout");
    }

    #[test]
    fn first_failure_stops_rolls_back_to_previous_and_spares_later_waves() {
        let f = Fake {
            bodies: HashMap::from([("http://h/stage", D.to_string())]),
            sick: vec!["http://h/trial-1"],
            ..Default::default()
        };
        // trial-1 never answers 2xx, also after rollback.
        let r = go(&f, false);
        assert_eq!(r[0].state, State::Done("healthy after 0s".into()));
        match &r[1].state {
            State::Failed { reason, rollback } => {
                assert!(reason.contains("health gate"), "{reason}");
                assert!(
                    rollback.contains("registry.example/app@old-trial-1"),
                    "{rollback}"
                );
            }
            s => panic!("{s:?}"),
        }
        assert_eq!(r[2].state, State::Skipped);
        assert_eq!(r[3].state, State::Skipped);
        let log = f.log.borrow();
        assert!(log.contains(&"rb trial-1 registry.example/app@old-trial-1".to_string()));
        assert!(
            !log.iter()
                .any(|l| l.contains("trial-2") || l.contains("prod-a"))
        );
        assert!(!log.iter().any(|l| l.starts_with("rb stage")));
    }

    #[test]
    fn failed_deploy_is_rolled_back_too() {
        let f = Fake {
            bodies: HashMap::from([("http://h/stage", D.to_string())]),
            bad_deploy: Some("trial-1"),
            ..Default::default()
        };
        let r = go(&f, false);
        assert!(
            matches!(&r[1].state, State::Failed { reason, .. } if reason.contains("deploy failed"))
        );
        assert!(f.log.borrow().iter().any(|l| l.starts_with("rb trial-1")));
    }

    #[test]
    fn rollback_wave_also_reverts_healthy_cells_of_the_same_wave_only() {
        let f = Fake {
            bodies: HashMap::from([("http://h/stage", D.to_string())]),
            bad_deploy: Some("trial-2"),
            ..Default::default()
        };
        let r = go(&f, true);
        assert_eq!(r[0].state, State::Done("healthy after 0s".into())); // staging untouched
        assert!(matches!(&r[1].state, State::WaveRolledBack(m) if m.contains("old-trial-1")));
        assert!(matches!(&r[2].state, State::Failed { .. }));
        let log = f.log.borrow();
        assert!(
            log.iter()
                .any(|l| l == "rb trial-2 registry.example/app@old-trial-2")
        );
        assert!(
            log.iter()
                .any(|l| l == "rb trial-1 registry.example/app@old-trial-1")
        );
        assert!(!log.iter().any(|l| l.starts_with("rb stage")));
    }

    #[test]
    fn fly_previous_image_comes_from_releases_json() {
        let f = Fake {
            bad_deploy: None,
            sick: vec!["http://h/stage"],
            ..Default::default()
        };
        go(&f, false);
        let log = f.log.borrow();
        assert!(log.contains(&"fly releases --app app-stage --image --json".to_string()));
        assert!(log.contains(
            &"fly deploy --image registry.example/app@sha256:old --app app-stage -c fly.stage.toml".to_string()
        ));
    }

    #[test]
    fn unknown_previous_image_deploys_nothing() {
        // A `fly releases` answer without an image.
        struct NoImage(Fake);
        impl Host for NoImage {
            fn run(&self, a: &[String], d: &Path, t: Duration) -> Result<Output, String> {
                if a[1] == "releases" {
                    return Ok(Output {
                        code: 0,
                        stdout: "[{}]".into(),
                        stderr: String::new(),
                        timed_out: None,
                    });
                }
                self.0.run(a, d, t)
            }
            fn get(&self, u: &str) -> Result<(u16, String), String> {
                self.0.get(u)
            }
            fn sleep(&self, s: u64) {
                self.0.sleep(s)
            }
        }
        let h = NoImage(Fake::default());
        let file = CellsFile::parse(CELLS, "cells.toml").unwrap();
        let r = rollout(
            &file,
            &h,
            &Opts {
                digest: D,
                rollback_wave: false,
                dir: Path::new("."),
                fly: "fly",
            },
        );
        assert!(
            matches!(&r[0].state, State::Failed { reason, .. } if reason.contains("nothing deployed"))
        );
        assert!(deploys(&h.0).is_empty());
    }

    #[test]
    fn empty_release_list_deploys_and_reports_no_rollback() {
        struct First(Fake);
        impl Host for First {
            fn run(&self, a: &[String], d: &Path, t: Duration) -> Result<Output, String> {
                if a[1] == "releases" {
                    return Ok(Output {
                        code: 0,
                        stdout: "[]".into(),
                        stderr: String::new(),
                        timed_out: None,
                    });
                }
                if a[1] == "deploy" {
                    self.0.run(a, d, t)?;
                    return Ok(Output {
                        code: 1,
                        stdout: String::new(),
                        stderr: String::new(),
                        timed_out: None,
                    });
                }
                self.0.run(a, d, t)
            }
            fn get(&self, u: &str) -> Result<(u16, String), String> {
                self.0.get(u)
            }
            fn sleep(&self, s: u64) {
                self.0.sleep(s)
            }
        }
        let h = First(Fake::default());
        let file = CellsFile::parse(CELLS, "cells.toml").unwrap();
        let r = rollout(
            &file,
            &h,
            &Opts {
                digest: D,
                rollback_wave: false,
                dir: Path::new("."),
                fly: "fly",
            },
        );
        assert!(!deploys(&h.0).is_empty());
        assert!(
            matches!(&r[0].state, State::Failed { reason, rollback } if reason.contains("deploy failed") && rollback.contains("not possible"))
        );
    }

    fn releases(json: &'static str) -> Fake {
        Fake {
            releases: Some(json),
            sick: vec!["http://h/stage"],
            ..Default::default()
        }
    }

    #[test]
    fn rollback_image_is_the_newest_successful_release() {
        // Newest (v4) failed, v3 is still running; listed out of order on purpose.
        let f = releases(
            r#"[{"Version":2,"Status":"complete","ImageRef":"reg/app:v2"},
                {"Version":4,"Status":"failed","ImageRef":"reg/app:v4"},
                {"Version":5,"Status":"running","ImageRef":"reg/app:v5"},
                {"Version":3,"Status":"complete","ImageRef":"reg/app:v3"}]"#,
        );
        go(&f, false);
        let d = deploys(&f);
        assert!(d[1].contains("--image reg/app:v3 "), "{d:?}");
    }

    #[test]
    fn only_failed_releases_is_a_first_deploy_again() {
        let mut f = releases(
            r#"[{"Version":3,"Status":"pending","ImageRef":"reg/app:v3"},
                {"Version":2,"Status":"failed","ImageRef":"reg/app:v2"},
                {"Version":1,"Status":"interrupted","ImageRef":""}]"#,
        );
        // Still unhealthy: deployed, and never rolled back to an image that failed.
        let r = go(&f, false);
        assert!(
            matches!(&r[0].state, State::Failed { reason, rollback }
                if reason.contains("health gate") && rollback.contains("not possible")),
            "{r:?}"
        );
        assert_eq!(deploys(&f).len(), 1);

        f.sick.clear();
        f.bodies.insert("http://h/stage", D.to_string());
        let r = go(&f, false);
        assert!(r.iter().all(|c| matches!(c.state, State::Done(_))), "{r:?}");
    }

    #[test]
    fn a_maybe_live_release_deploys_nothing_and_names_the_fix() {
        for json in [
            // `running`: a deploy in progress, or a finished one whose final status was lost.
            r#"[{"Version":2,"Status":"failed","ImageRef":"reg/app:v2"},
                {"Version":1,"Status":"running","ImageRef":"reg/app:v1"}]"#,
            // Successful, but its image is unknown.
            r#"[{"Version":2,"Status":"failed","ImageRef":"reg/app:v2"},
                {"Version":1,"Status":"complete","ImageRef":""}]"#,
            // A status hoist does not know.
            r#"[{"Version":1,"Status":"new-status","ImageRef":"reg/app:v1"}]"#,
        ] {
            let f = releases(json);
            let r = go(&f, false);
            let State::Failed { reason, .. } = &r[0].state else {
                panic!("{r:?}")
            };
            assert!(reason.contains("nothing deployed"), "{reason}");
            assert!(
                reason.contains("`fly releases --app app-stage --image`"),
                "{reason}"
            );
            assert!(
                reason.contains(&format!(
                    "`fly deploy --image registry.example/app@{D} --app app-stage -c fly.stage.toml`"
                )),
                "{reason}"
            );
            assert!(deploys(&f).is_empty());
        }
    }

    #[test]
    fn a_full_page_of_failed_releases_may_hide_a_successful_one() {
        let page = |n: usize| {
            let r: Vec<_> = (1..=n)
                .map(|v| serde_json::json!({"Version": v, "Status": "failed", "ImageRef": "i"}))
                .collect();
            serde_json::to_string(&r).unwrap()
        };
        assert_eq!(
            parse_fly_release(&page(FLY_RELEASES_PAGE - 1), ""),
            Ok(None)
        );
        let e = parse_fly_release(&page(FLY_RELEASES_PAGE), "by hand").unwrap_err();
        assert!(e.contains("older") && e.contains("by hand"), "{e}");
        let e = parse_fly_release("not json", "by hand").unwrap_err();
        assert!(!e.contains("by hand"), "{e}");
    }

    #[test]
    fn every_command_gets_the_cells_deadline() {
        let f = Fake {
            bad_deploy: Some("a"),
            ..Default::default()
        };
        let toml = r#"
version = 1
[[cell]]
name = "a"
wave = "trial"
driver = "command"
health_url = "http://h/a"
command_timeout_secs = 42
[cell.command]
deploy = ["dep", "{cell}"]
rollback = ["rb", "{cell}"]
current = ["cur", "{cell}"]
"#;
        let file = CellsFile::parse(toml, "cells.toml").unwrap();
        let opts = Opts {
            digest: D,
            rollback_wave: false,
            dir: Path::new("."),
            fly: "fly",
        };
        rollout(&file, &f, &opts);
        assert_eq!(*f.deadlines.borrow(), [Duration::from_secs(42); 3]);
    }

    #[test]
    fn command_timeout_defaults_to_15_minutes_and_rejects_0() {
        let file = CellsFile::parse(CELLS, "cells.toml").unwrap();
        assert_eq!(file.cells[0].command_deadline(), Duration::from_secs(900));
        let zero = CELLS.replacen(
            "wave = \"trial\"",
            "wave = \"trial\"\ncommand_timeout_secs = 0",
            1,
        );
        let e = CellsFile::parse(&zero, "cells.toml").unwrap_err();
        assert!(format!("{e:?}").contains("command_timeout_secs"), "{e:?}");
    }

    /// The real host, with a sub-second deadline instead of the cell's.
    #[cfg(unix)]
    struct Quick(crate::fleet::run::SystemHost);
    #[cfg(unix)]
    impl Host for Quick {
        fn run(&self, a: &[String], d: &Path, _: Duration) -> Result<Output, String> {
            self.0.run(a, d, Duration::from_millis(200))
        }
        fn get(&self, _: &str) -> Result<(u16, String), String> {
            Ok((200, "ok".into()))
        }
        fn sleep(&self, _: u64) {}
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_deploy_hits_the_deadline_and_is_rolled_back() {
        let toml = r#"
version = 1
[[cell]]
name = "a"
wave = "trial"
driver = "command"
health_url = "http://h/a"
[cell.command]
deploy = ["sh", "-c", "sleep 5 & wait"]
rollback = ["true"]
"#;
        let file = CellsFile::parse(toml, "cells.toml").unwrap();
        let opts = Opts {
            digest: D,
            rollback_wave: false,
            dir: Path::new("."),
            fly: "fly",
        };
        let started = std::time::Instant::now();
        let r = rollout(&file, &Quick(crate::fleet::run::SystemHost), &opts);
        assert!(started.elapsed() < Duration::from_secs(4));
        match &r[0].state {
            State::Failed { reason, rollback } => {
                assert!(reason.contains("deadline of 200ms"), "{reason}");
                assert!(rollback.starts_with("rolled back"), "{rollback}");
            }
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn command_rollback_with_image_needs_a_current_command() {
        let toml = r#"
version = 1
[[cell]]
name = "a"
wave = "trial"
driver = "command"
health_url = "http://h/a"
[cell.command]
deploy = ["dep", "{image}"]
rollback = ["rb", "{image}"]
"#;
        let e = CellsFile::parse(toml, "cells.toml").unwrap_err();
        assert!(format!("{e:?}").contains("{image}"), "{e:?}");
    }
}
