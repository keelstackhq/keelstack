//! `keel up` on an existing keelstack repo (K5): the whole move in one command. Preflight has run
//! already (it gates every `up`). Then: repoint and migrate (`migrate::run`, one PR), the bosun
//! mode preset (`bosun migrate --to MODE`), `bosun gate-app advance` (PR A, later PR B) and ONE
//! owner line. Every step is a subprocess; keel never merges.
use crate::cli::{Cli, Command, MigrateArgs, UpArgs};
use crate::error::KeelError;
use crate::exec::{Cmd, Runner};
use crate::migrate::{self, MAction, MigrateReport};
use crate::report::{Action, ChecklistEntry, HumanStep, Report, Status, StepResult};
use crate::tools::{failure, gh, json, not_found};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

const TOOL_TIMEOUT: Duration = Duration::from_secs(600);
pub const DEFAULT_MODE: &str = "autonomous";

/// Which side of `keel up` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpPath {
    Bootstrap,
    Upgrade,
}

impl UpPath {
    pub fn as_str(self) -> &'static str {
        match self {
            UpPath::Bootstrap => "bootstrap",
            UpPath::Upgrade => "upgrade",
        }
    }
}

/// Dispatch on `.splice/lock.toml` (`--new` / `--existing` force a side) and say why.
pub fn choose(dir: &Path, a: &UpArgs) -> Result<(UpPath, String), KeelError> {
    let lock = dir.join(".splice/lock.toml").is_file();
    let (path, reason) = if a.new {
        (UpPath::Bootstrap, "--new: bootstrap forced".to_string())
    } else if a.existing {
        if !lock {
            return Err(KeelError::Fix {
                message: "--existing needs `.splice/lock.toml`: this checkout has no splice lock, so it is not an existing keelstack repo".into(),
                fix: "run `keel up --new --repo OWNER/NAME --template rust` to bootstrap, or -C the right checkout".into(),
            });
        }
        (UpPath::Upgrade, "--existing: upgrade forced".to_string())
    } else if lock && bootstrapping(dir, a) {
        (
            UpPath::Bootstrap,
            "keel.toml names a template: this repo is mid-bootstrap, continue it".to_string(),
        )
    } else if lock {
        (
            UpPath::Upgrade,
            ".splice/lock.toml found: an existing keelstack repo, upgrade".to_string(),
        )
    } else {
        (
            UpPath::Bootstrap,
            "no .splice/lock.toml: a new repo, bootstrap".to_string(),
        )
    };
    if path == UpPath::Bootstrap {
        let flag = [
            ("--to", a.to.is_some()),
            ("--mode", a.mode.is_some()),
            ("--branch", a.branch.is_some()),
            ("--dry-run", a.dry_run),
        ]
        .into_iter()
        .find_map(|(f, set)| set.then_some(f));
        if let Some(f) = flag {
            return Err(KeelError::Usage(format!(
                "{f} is for the upgrade path (a repo with `.splice/lock.toml`); this run is a bootstrap ({reason}); use `keel plan` to preview a bootstrap"
            )));
        }
    }
    Ok((path, reason))
}

/// A repo whose bootstrap `keel up` wrote `keel.toml` with a `template` (or that is given one by
/// flag) is still being bootstrapped: rerunning `keel up` continues it even though the render
/// step already wrote `.splice/lock.toml`. `--existing` forces the upgrade.
fn bootstrapping(dir: &Path, a: &UpArgs) -> bool {
    if a.template.is_some() || a.pieces.is_some() {
        return true;
    }
    crate::manifest::Manifest::load(dir)
        .ok()
        .and_then(|m| m.template)
        .is_some_and(|t| t != "none")
}

/// The pipeline's result: the report (same shape as a bootstrap report) plus what `data` says.
pub struct UpReport {
    pub report: Report,
    pub reason: String,
    pub target: String,
    pub mode: String,
    pub dry_run: bool,
    pub migrate: MigrateReport,
}

fn action_of(a: MAction) -> Action {
    match a {
        MAction::Ok | MAction::Skipped => Action::Ok,
        MAction::Done => Action::Done,
        MAction::WouldRun => Action::WouldRun,
        MAction::Pending => Action::Pending,
        MAction::Failed => Action::Failed,
        MAction::NotReached => Action::NotReached,
    }
}

fn owner_line(target: &str) -> String {
    format!("npx -y @keelstackhq/keel@{target} owner")
}

/// What the PR body says: each step after this PR, and the one owner line.
fn body_note(target: &str, mode: &str, free_private: bool) -> String {
    if free_private {
        return format!(
            "## keel up\n\nA private repo on GitHub Free (D-032). One command moved this repo; the steps, in order:\n\n1. preflight (read-only, before any write)\n2. repoint and migrate: this PR\n3. `bosun enforcement --set local`: bosun judges and merges locally\n4. mode preset: `bosun migrate --to {mode}` (no gate App, signer, environments or environment secrets)\n\nNOT enforced by GitHub here: required checks and rulesets, environment branch policies, auto-merge. Instead: bosun local gates, the orchestrator guard (it merges only with `bosun merge`) and the owner's approval (a GitHub review or `/bosun approve <sha>`).\n"
        );
    }
    let mut s = String::from(
        "## keel up\n\nOne command moved this repo; the steps, in order:\n\n1. preflight (read-only, before any write)\n2. repoint and migrate: this PR\n",
    );
    s.push_str(&format!(
        "3. mode preset: `bosun migrate --to {mode}` (opens its own gated PR)\n"
    ));
    if mode == DEFAULT_MODE {
        s.push_str(
            "4. gate App: `bosun gate-app advance` (PR A now, PR B after the owner's run)\n\n## Owner, once, on a computer\n\n",
        );
        s.push_str(&format!("`{}`\n", owner_line(target)));
        s.push_str("\nThen run `keel up` again: it makes PR B.\n");
    }
    s
}

fn step(id: &str, action: Action, detail: impl Into<String>) -> StepResult {
    StepResult {
        id: id.into(),
        action,
        detail: detail.into(),
    }
}

fn bosun(dir: &Path, args: &[&str]) -> Cmd {
    Cmd::new("bosun", args).dir(dir).timeout(TOOL_TIMEOUT)
}

/// `bosun migrate --to MODE`.
fn mode_step(r: &dyn Runner, dir: &Path, mode: &str) -> StepResult {
    let c = bosun(dir, &["--json", "migrate", "--to", mode]);
    let o = r.run(&c);
    if o.code == 0 {
        let data = json(&o)
            .map(|v| v.get("data").cloned().unwrap_or(v))
            .unwrap_or(Value::Null);
        let skipped = crate::tools::bosun::skipped(&data);
        let mut detail = format!("bosun migrate --to {mode}");
        if !skipped.is_empty() {
            detail.push_str(&format!("; bosun skipped: {}", skipped.join(", ")));
        }
        step("mode-preset", Action::Done, detail)
    } else {
        step("mode-preset", Action::Failed, failure(&c, &o))
    }
}

/// A rerun with nothing left to write: the migration PR is merged, so finish it (bosun joins and
/// amends the plans; idempotent, needs a token). bosun's own `migrate --to` does this when it
/// plans nothing; keel skips that call, so it runs `migrate --finish` itself, in a throwaway
/// detached worktree of `origin/<default>` (never the user's dirty checkout). Never fails the
/// run: bosun refuses while a PR is still open, and an old bosun has no `--finish`.
fn finish_note(r: &dyn Runner, dir: &Path) -> String {
    let Some(default) = origin_default(r, dir) else {
        return String::new();
    };
    let git = |args: &[&str]| r.run(&Cmd::new("git", args).dir(dir)).code == 0;
    if !git(&["fetch", "origin", "--", &default]) {
        return String::new();
    }
    let Ok(wt) = worktree_path(r, dir, "finish") else {
        return String::new();
    };
    let wts = wt.display().to_string();
    if !git(&[
        "worktree",
        "add",
        "--detach",
        &wts,
        &format!("origin/{default}"),
    ]) {
        return String::new();
    }
    let o = r.run(&bosun(&wt, &["--json", "migrate", "--finish"]));
    close_worktree(r, dir, &wt);
    match o.code {
        0 => "; migration finished (bosun migrate --finish)".into(),
        _ => finish_failure(&o),
    }
}

/// Why `bosun migrate --finish` did not finish. Exit 3 is bosun's "PR not merged yet"; any other
/// failure (exit 1: missing GITHUB_TOKEN, a failed plan amend; exit 2: an old bosun) shows bosun's
/// own message and fix. bosun writes one JSON envelope on stdout (`error.message`, `error.fix`);
/// without one, the first non-empty line of stderr then stdout.
fn finish_failure(o: &crate::exec::Out) -> String {
    if o.code == 3 {
        return "; bosun migrate --finish did not finish yet (rerun after the PR merges)".into();
    }
    let env: Option<serde_json::Value> = serde_json::from_str(o.stdout.trim()).ok();
    let field = |k: &str| {
        env.as_ref()
            .and_then(|v| v["error"][k].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let text = match (field("message"), field("fix")) {
        (Some(m), Some(f)) => format!("{m} (fix: {f})"),
        (Some(m), None) => m.to_string(),
        _ => o
            .stderr
            .lines()
            .chain(o.stdout.lines().filter(|_| env.is_none()))
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("no output")
            .to_string(),
    };
    format!(
        "; bosun migrate --finish did not finish (exit {}): {text}",
        o.code
    )
}

/// `bosun gate-app advance`: the step, whether the owner's run is finished, and the human item
/// while PR B waits for its approval. An old bosun without it is `pending`.
fn gate_step(r: &dyn Runner, dir: &Path) -> (StepResult, bool, Option<HumanStep>) {
    let c = bosun(dir, &["--json", "gate-app", "advance"]);
    let o = r.run(&c);
    if not_found(&o) || o.code == 2 {
        return (
            step(
                "gate-app",
                Action::Pending,
                "this bosun has no `gate-app advance`; update bosun (keel up --to a newer release) and rerun",
            ),
            false,
            None,
        );
    }
    let v = json(&o);
    let data = v
        .as_ref()
        .map(|v| v.get("data").cloned().unwrap_or(v.clone()))
        .unwrap_or(Value::Null);
    let phase = data["step"].as_str().unwrap_or("advanced");
    let owner_done = matches!(phase, "pr-b" | "done");
    if o.code != 0 && o.code != 5 {
        return (
            step("gate-app", Action::Failed, failure(&c, &o)),
            false,
            None,
        );
    }
    let number = data["pr"]["number"].as_u64();
    let detail = match number {
        Some(n) => format!("{phase}: PR #{n}"),
        None => phase.to_string(),
    };
    // PR B open and waiting is not "done": the setup finishes when a human approves and merges it.
    let waiting = phase == "pr-b";
    let action = if o.code == 5 || waiting {
        Action::Pending
    } else {
        Action::Done
    };
    let human = waiting.then(|| HumanStep {
        id: "approve-pr-b".into(),
        title: match number {
            Some(n) => format!("Approve PR B #{n}: the gate App setup finishes when it is merged"),
            None => "Approve PR B: the gate App setup finishes when it is merged".into(),
        },
        url: data["pr"]["url"].as_str().unwrap_or("").to_string(),
        command: String::new(),
    });
    let detail = if waiting {
        format!("{detail} waits for approval")
    } else {
        detail
    };
    (step("gate-app", action, detail), owner_done, human)
}

/// A step the free-private path does not run (D-032), reported with why.
fn free_private_skip(id: &str) -> StepResult {
    let what = match id {
        "gate-app" => "no gate App and no CI signer",
        _ => "no owner run: it would create no App, signer or environment",
    };
    step(
        id,
        Action::Ok,
        format!(
            "skipped on a free private repo (D-032): {what}; the owner approves (a review or `/bosun approve <sha>`) and the orchestrator merges with `bosun merge`"
        ),
    )
}

/// `bosun enforcement --set local`, in the checkout (bosun never commits): `settle` commits what
/// it wrote onto the migration branch.
fn enforcement_step(r: &dyn Runner, dir: &Path, dry: bool) -> StepResult {
    if dry {
        return step(
            "enforcement",
            Action::WouldRun,
            "would run: bosun enforcement --set local",
        );
    }
    match crate::tools::bosun::enforcement(r, dir, true) {
        Err(e) => step("enforcement", Action::Failed, e),
        Ok(e) if e.changed => step(
            "enforcement",
            Action::Done,
            "bosun enforcement is local (.bosun/bosun.toml)",
        ),
        Ok(_) => step(
            "enforcement",
            Action::Ok,
            "bosun enforcement is already local",
        ),
    }
}

/// A temporary worktree of the migration branch: the migration never touches the user's checkout,
/// so the steps that write files (enforcement, mode preset) run here, commit and push.
fn open_worktree(
    r: &dyn Runner,
    dir: &Path,
    branch: &str,
    custom: bool,
    target: &str,
) -> Result<std::path::PathBuf, String> {
    let git = |args: &[&str]| {
        let c = Cmd::new("git", args).dir(dir);
        let o = r.run(&c);
        if o.code == 0 {
            Ok(o.stdout)
        } else {
            Err(failure(&c, &o))
        }
    };
    let common = git(&["rev-parse", "--git-common-dir"])?;
    let common = Path::new(common.trim());
    let common = if common.is_absolute() {
        common.to_path_buf()
    } else {
        dir.join(common)
    };
    let wt = common.join("keel").join(if target == "finish" {
        "up-finish".into()
    } else {
        format!("up-v{target}")
    });
    let _ = git(&["worktree", "remove", "--force", &wt.display().to_string()]);
    let _ = std::fs::create_dir_all(wt.parent().unwrap_or(&common));
    let wts = wt.display().to_string();
    if custom {
        // The pushed branch, detached: the checkout may have it checked out.
        git(&["fetch", "origin", "--", branch])?;
        git(&[
            "worktree",
            "add",
            "--detach",
            &wts,
            &format!("origin/{branch}"),
        ])?;
    } else {
        git(&["worktree", "add", &wts, branch])?;
    }
    Ok(wt)
}

/// The branch origin calls its default (`git ls-remote --symref origin HEAD`).
fn origin_default(r: &dyn Runner, dir: &Path) -> Option<String> {
    let o = r.run(&Cmd::new("git", &["ls-remote", "--symref", "origin", "HEAD"]).dir(dir));
    if o.code != 0 {
        return None;
    }
    o.stdout.lines().find_map(|l| {
        l.strip_prefix("ref: refs/heads/")
            .and_then(|b| b.split_whitespace().next())
            .map(String::from)
    })
}

/// No migration branch (a rerun, nothing to migrate): a detached worktree for the settings
/// branch. It starts from `origin/<settings>` when that exists (an earlier run's pending commits),
/// else from `origin/<default>`, so a step that writes files never commits in the user's checkout
/// and every push is a fast-forward. That holds only while the branch has an OPEN PR: a stale
/// branch (merged, closed, or no PR) is left alone (never force-pushed) and the next free name
/// `<settings>-2`, `-3`, ... starts fresh from `origin/<default>`. Returns the worktree, the
/// default branch, the settings branch actually used and whether it is an earlier run's open one.
fn open_default_worktree(
    r: &dyn Runner,
    dir: &Path,
    target: &str,
    settings: &str,
) -> Result<(std::path::PathBuf, String, String, bool), String> {
    let default = origin_default(r, dir)
        .ok_or_else(|| "cannot find the default branch of `origin`".to_string())?;
    let git = |args: &[&str]| {
        let c = Cmd::new("git", args).dir(dir);
        let o = r.run(&c);
        if o.code == 0 {
            Ok(o.stdout)
        } else {
            Err(failure(&c, &o))
        }
    };
    git(&["fetch", "origin", "--", &default])?;
    let on_origin = |b: &str| -> Result<bool, String> {
        Ok(
            !git(&["ls-remote", "--heads", "origin", &format!("refs/heads/{b}")])?
                .trim()
                .is_empty(),
        )
    };
    let mut branch = settings.to_string();
    let mut reuse = false;
    if on_origin(&branch)? {
        // A failed lookup (gh not logged in, no network) must not make an open branch look stale:
        // that would open another `-N` branch and PR on every rerun. Reuse it instead.
        let open =
            match gh::repo_of_dir(r, dir).and_then(|repo| gh::pr_lookup(r, dir, &repo, &branch)) {
                Ok(pr) => pr.is_some_and(|p| p.state == "OPEN"),
                Err(_) => true,
            };
        if open {
            reuse = true;
        } else {
            let mut n = 2;
            loop {
                let cand = format!("{settings}-{n}");
                if !on_origin(&cand)? {
                    branch = cand;
                    break;
                }
                n += 1;
                if n > 50 {
                    return Err(format!("no free settings branch name after {settings}-50"));
                }
            }
        }
    }
    let base = if reuse {
        git(&["fetch", "origin", "--", &branch])?;
        format!("origin/{branch}")
    } else {
        format!("origin/{default}")
    };
    let wt = worktree_path(r, dir, target)?;
    let wts = wt.display().to_string();
    git(&["worktree", "add", "--detach", &wts, &base])?;
    Ok((wt, default, branch, reuse))
}

fn worktree_path(r: &dyn Runner, dir: &Path, target: &str) -> Result<std::path::PathBuf, String> {
    let c = Cmd::new("git", &["rev-parse", "--git-common-dir"]).dir(dir);
    let o = r.run(&c);
    if o.code != 0 {
        return Err(failure(&c, &o));
    }
    let common = Path::new(o.stdout.trim());
    let common = if common.is_absolute() {
        common.to_path_buf()
    } else {
        dir.join(common)
    };
    let wt = common.join("keel").join(if target == "finish" {
        "up-finish".into()
    } else {
        format!("up-v{target}")
    });
    let wts = wt.display().to_string();
    let _ = r.run(&Cmd::new("git", &["worktree", "remove", "--force", &wts]).dir(dir));
    let _ = std::fs::create_dir_all(wt.parent().unwrap_or(&common));
    Ok(wt)
}

fn close_worktree(r: &dyn Runner, dir: &Path, wt: &Path) {
    let c = Cmd::new(
        "git",
        &["worktree", "remove", "--force", &wt.display().to_string()],
    )
    .dir(dir);
    let _ = r.run(&c);
    let _ = std::fs::remove_dir_all(wt);
}

/// Whether a file-writing step has anything to write, asked read-only in the checkout: bosun's own
/// read (`enforcement`) or dry run (`migrate --dry-run`). Unsure (an old bosun, an error) counts
/// as "writes": the step then runs in a worktree, and a clean tree there commits nothing.
///
/// Limit: this looks at the user's checkout, while the write targets `origin/<default>` (or the
/// migration branch). A checkout behind or ahead of origin can misjudge; the cost is a missed
/// settings PR (rerun after pulling) or a clean worktree that commits nothing.
fn would_write(r: &dyn Runner, dir: &Path, id: &str, mode: &str) -> bool {
    if id == "enforcement" {
        return crate::tools::bosun::enforcement(r, dir, false).map_or(true, |e| e.mode != "local");
    }
    let o = r.run(&bosun(
        dir,
        &["--json", "migrate", "--to", mode, "--dry-run"],
    ));
    if o.code != 0 {
        return true;
    }
    json(&o)
        .map(|v| v.get("data").cloned().unwrap_or(v))
        .and_then(|d| d["changed"].as_bool())
        .unwrap_or(true)
}

/// A step must never leave a dirty tree for the next one: commit exactly what it wrote onto the
/// migration branch and push it (plain push; the PR picks it up). Clean tree: nothing to do and
/// `false`; `true` when it pushed.
fn settle(
    r: &dyn Runner,
    dir: &Path,
    branch: Option<&str>,
    detached_to: Option<&str>,
    message: &str,
) -> Result<bool, String> {
    let st = Cmd::new("git", &["status", "--porcelain", "-z", "-uall"]).dir(dir);
    let o = r.run(&st);
    if o.code != 0 {
        return Err(failure(&st, &o));
    }
    // `XY path\0`; a rename or copy is followed by its origin path as one more entry.
    let mut paths: Vec<String> = Vec::new();
    let mut origins: Vec<String> = Vec::new();
    let mut it = o.stdout.split('\0').filter(|e| !e.is_empty());
    while let Some(e) = it.next() {
        if e.len() <= 3 {
            continue;
        }
        paths.push(e[3..].to_string());
        let renamed =
            matches!(e.as_bytes()[0], b'R' | b'C') || matches!(e.as_bytes()[1], b'R' | b'C');
        if renamed && let Some(from) = it.next() {
            origins.push(from.to_string());
        }
    }
    if paths.is_empty() && origins.is_empty() {
        return Ok(false);
    }
    let Some(branch) = branch else {
        return Err(format!(
            "the step changed {} but there is no migration branch to commit it onto; commit it by hand and push it to the PR",
            paths.join(", ")
        ));
    };
    crate::tools::git::commit_paths_dropping(r, dir, &paths, &origins, message)?;
    let refspec = format!("HEAD:refs/heads/{branch}");
    let push = match detached_to {
        Some(_) => Cmd::new("git", &["push", "origin", &refspec]),
        None => Cmd::new("git", &["push", "-u", "origin", branch]),
    }
    .dir(dir);
    let o = r.run(&push);
    if o.code != 0 {
        return Err(failure(&push, &o));
    }
    Ok(true)
}

fn checklist_human(e: &ChecklistEntry) -> HumanStep {
    HumanStep {
        id: e.id.clone(),
        title: e.title.clone(),
        url: e.url.clone(),
        command: e.command.clone(),
    }
}

/// Run the upgrade pipeline in `cli.dir`.
pub fn run(cli: &Cli, reason: &str, r: &dyn Runner) -> Result<UpReport, KeelError> {
    let Command::Up(a) = &cli.command else {
        return Err(KeelError::Usage("not an up command".into()));
    };
    let dir = cli.dir.as_path();
    let mode = a.mode.clone().unwrap_or_else(|| DEFAULT_MODE.into());
    let target =
        a.to.clone()
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    // D-032: a private repo on GitHub Free has no GitHub-side gates; the run takes the
    // free-private path (bosun enforcement local, no gate App, signer or owner run).
    let forced = crate::steps::preflight::forced_cached(r, cli).map(|f| f.0);
    let free_private = crate::steps::preflight::repo_of_up(r, cli)
        .is_some_and(|repo| crate::steps::preflight::free_private_forced(r, &repo, forced));
    let margs = MigrateArgs {
        to: Some(target.clone()),
        dry_run: a.dry_run,
        // A cloud session pushes its own branch and opens no PR; otherwise ONE PR.
        pr: a.branch.is_none() && !a.dry_run,
        branch: a.branch.clone(),
        drift: "seed".into(),
        body_note: Some(body_note(&target, &mode, free_private)),
        ..MigrateArgs::default()
    };
    let m = migrate::run(dir, &margs, r)?;
    let mut steps = vec![step(
        "preflight",
        Action::Ok,
        "checked before any write (see `keel preflight`)",
    )];
    steps.extend(m.steps.iter().map(|s| StepResult {
        id: s.id.clone(),
        action: action_of(s.action),
        detail: s.detail.clone(),
    }));
    // The gate App and the owner run exist only where GitHub enforces the gates.
    let autonomous = mode == DEFAULT_MODE && !free_private;
    let mut failed = m.exit_code != 0 && m.exit_code != 5 && !a.dry_run;
    let mut owner_done = false;
    let mut extra: Vec<HumanStep> = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    if free_private {
        rest.push("enforcement");
    }
    rest.push("mode-preset");
    if autonomous {
        rest.push("gate-app");
    }
    // The file-writing steps run in a worktree (never in the user's checkout). With a migration
    // branch it is that branch's; without one (a rerun, nothing to migrate) it is opened lazily,
    // only when a step has something to write, on the settings branch: it commits there and opens
    // (or reuses) a PR through the same code path as the migration PR.
    let mut work: Option<Result<std::path::PathBuf, String>> = None;
    let mut opened = None;
    let mut settings = format!("keel/up-v{target}-settings");
    let mut default_branch = String::new();
    let mut preexisting = false;
    let (mut commit_branch, mut detached_to) = match (m.branch.as_deref(), a.branch.as_deref()) {
        (Some(b), to) => (b.to_string(), to.map(String::from)),
        (None, _) => (settings.clone(), Some(settings.clone())),
    };
    let fallback = m.branch.is_none();
    for id in rest {
        let writer = matches!(id, "enforcement" | "mode-preset");
        let mut nothing = false;
        if writer && !failed && !a.dry_run && work.is_none() {
            if fallback && !would_write(r, dir, id, &mode) {
                nothing = true;
            } else {
                let wt = match m.branch.as_deref() {
                    Some(b) => open_worktree(r, dir, b, a.branch.is_some(), &target),
                    None => {
                        open_default_worktree(r, dir, &target, &settings).map(|(w, d, b, e)| {
                            default_branch = d;
                            preexisting = e;
                            settings = b.clone();
                            commit_branch = b.clone();
                            detached_to = Some(b);
                            w
                        })
                    }
                };
                if let Ok(w) = &wt {
                    opened = Some(w.clone());
                }
                work = Some(wt);
            }
        }
        let s = if failed {
            step(id, Action::NotReached, "")
        } else if nothing {
            let what = if id == "enforcement" {
                "bosun enforcement is already local".to_string()
            } else {
                format!("bosun migrate --to {mode}: nothing to change")
            };
            let mut what = what;
            if fallback && id == "mode-preset" && !a.dry_run {
                what.push_str(&finish_note(r, dir));
            }
            step(id, Action::Ok, what)
        } else if !a.dry_run && writer && matches!(work, Some(Err(_))) {
            let e = work.clone().and_then(|w| w.err()).unwrap_or_default();
            step(
                id,
                Action::Failed,
                format!("cannot open a worktree of the migration branch: {e}"),
            )
        } else if id == "enforcement" {
            let at = work.as_ref().and_then(|w| w.as_ref().ok());
            enforcement_step(r, at.map_or(dir, |p| p.as_path()), a.dry_run)
        } else if a.dry_run {
            let what = match id {
                "mode-preset" => format!("would run: bosun migrate --to {mode}"),
                _ => "would run: bosun gate-app advance".into(),
            };
            step(id, Action::WouldRun, what)
        } else if id == "mode-preset" {
            let at = work.as_ref().and_then(|w| w.as_ref().ok());
            mode_step(r, at.map_or(dir, |p| p.as_path()), &mode)
        } else {
            let (s, done, h) = gate_step(r, dir);
            owner_done = done;
            extra.extend(h);
            s
        };
        let mut s = s;
        if writer && !a.dry_run && !nothing && s.action != Action::Failed {
            let msg = if id == "enforcement" {
                "chore: bosun enforcement = local (free private repo, D-032)".to_string()
            } else {
                format!("chore: bosun migrate --to {mode} (mode preset)")
            };
            let at = work.as_ref().and_then(|w| w.as_ref().ok());
            match settle(
                r,
                at.map_or(dir, |p| p.as_path()),
                Some(&commit_branch),
                detached_to.as_deref(),
                &msg,
            ) {
                Err(e) => s = step(id, Action::Failed, e),
                Ok(true) if fallback && a.branch.is_none() => {
                    let title = format!("chore: keel up v{target} settings");
                    let body = format!(
                        "## keel up\n\nThe steps `keel up` ran after the migration to v{target} was merged (nothing was left to migrate): bosun enforcement and the mode preset (`{mode}`). Merge this PR to finish them.\n"
                    );
                    match migrate::ensure_pr(
                        r,
                        dir,
                        &settings,
                        &default_branch,
                        &title,
                        &body,
                        &|| Ok(()),
                    ) {
                        Ok(pr) => s
                            .detail
                            .push_str(&format!("; committed to {settings}: PR {}", pr.url)),
                        Err(e) => s = step(id, Action::Failed, e),
                    }
                }
                Ok(true) => s.detail.push_str(&format!("; committed to {settings}")),
                Ok(false) if fallback && preexisting => {
                    // The open PR's URL (and a reopened one if it was closed meanwhile).
                    let title = format!("chore: keel up v{target} settings");
                    let url = migrate::ensure_pr(
                        r,
                        dir,
                        &settings,
                        &default_branch,
                        &title,
                        "keel up settings (see the earlier run)",
                        &|| Ok(()),
                    );
                    match url {
                        Ok(pr) => s.detail.push_str(&format!(
                            "; already pending on {settings}: PR {} (merge it)",
                            pr.url
                        )),
                        Err(e) => s = step(id, Action::Failed, e),
                    }
                }
                Ok(false) => {}
            }
        }
        failed |= s.action == Action::Failed;
        steps.push(s);
    }
    if let Some(wt) = opened {
        close_worktree(r, dir, &wt);
    }
    if free_private && mode == DEFAULT_MODE {
        steps.push(free_private_skip("gate-app"));
        steps.push(free_private_skip("owner"));
    }
    if autonomous {
        steps.push(step(
            "owner",
            if failed || a.dry_run {
                Action::NotReached
            } else if owner_done {
                Action::Ok
            } else {
                Action::Pending
            },
            if owner_done {
                "the owner's run is finished".to_string()
            } else {
                owner_line(&target)
            },
        ));
    }
    let mut checklist: Vec<ChecklistEntry> = m.checklist.clone();
    if !failed && !a.dry_run && !extra.is_empty() {
        checklist.extend(crate::report::build_checklist(&extra, &[]));
    }
    if autonomous && !failed && !a.dry_run && !owner_done {
        let h = HumanStep {
            id: "owner".into(),
            title: "Run the owner command once, on a computer: it creates the gate App and the signer, approves PR A and finishes the setup".into(),
            url: String::new(),
            command: owner_line(&target),
        };
        checklist.extend(crate::report::build_checklist(&[h], &[]));
    }
    // Computer entries first, otherwise in order.
    let (mut computer, phone): (Vec<_>, Vec<_>) =
        checklist.into_iter().partition(|e| e.device == "computer");
    computer.extend(phone);
    let checklist = computer;
    let exit_code = if failed {
        if m.exit_code != 0 && m.exit_code != 5 {
            m.exit_code
        } else {
            1
        }
    } else if a.dry_run {
        m.exit_code
    } else if checklist.is_empty() {
        0
    } else {
        5
    };
    let status = if failed {
        Status::Failed
    } else if a.dry_run {
        Status::Planned
    } else if checklist.is_empty() {
        Status::Done
    } else {
        Status::Human
    };
    let report = Report {
        command: "up".into(),
        status,
        steps,
        human_step: checklist.first().map(checklist_human),
        exit_code,
        items: Vec::new(),
        checklist,
        verify: None,
    };
    Ok(UpReport {
        report,
        reason: reason.into(),
        target,
        mode,
        dry_run: a.dry_run,
        migrate: m,
    })
}

/// The `data` object of an `up` JSON report.
pub fn data(path: UpPath, reason: &str, extra: Option<&UpReport>) -> Value {
    let mut d = json!({ "path": path.as_str(), "reason": reason });
    if let Some(u) = extra {
        d["target"] = u.target.clone().into();
        d["mode"] = u.mode.clone().into();
        d["dry_run"] = u.dry_run.into();
        d["branch"] = serde_json::to_value(&u.migrate.branch).unwrap_or(Value::Null);
        d["pr"] = serde_json::to_value(&u.migrate.pr).unwrap_or(Value::Null);
        d["migrate"] = serde_json::to_value(&u.migrate).unwrap_or(Value::Null);
    }
    d
}

/// The report as one JSON object with `data.path` and `data.reason`.
pub fn render_json(
    report: &Report,
    path: UpPath,
    reason: &str,
    extra: Option<&UpReport>,
) -> String {
    let mut v: Value = serde_json::from_str(&crate::report::render_json(report))
        .expect("report serializes to an object");
    v["data"] = data(path, reason, extra);
    v.to_string()
}

pub fn render_text(u: &UpReport) -> String {
    let mut out = format!("path: upgrade ({})\n", u.reason);
    out.push_str(&crate::report::render_text(&u.report));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(lock: bool) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        if lock {
            std::fs::create_dir(d.path().join(".splice")).unwrap();
            std::fs::write(d.path().join(".splice/lock.toml"), "").unwrap();
        }
        d
    }

    #[test]
    fn the_lock_file_picks_the_side_and_the_flags_force_it() {
        let a = UpArgs::default();
        assert_eq!(choose(dir(false).path(), &a).unwrap().0, UpPath::Bootstrap);
        assert_eq!(choose(dir(true).path(), &a).unwrap().0, UpPath::Upgrade);
        let new = UpArgs {
            new: true,
            ..UpArgs::default()
        };
        assert_eq!(choose(dir(true).path(), &new).unwrap().0, UpPath::Bootstrap);
        let ex = UpArgs {
            existing: true,
            ..UpArgs::default()
        };
        assert_eq!(choose(dir(true).path(), &ex).unwrap().0, UpPath::Upgrade);
        assert!(choose(dir(false).path(), &ex).is_err());
        // A repo mid-bootstrap (keel.toml names a template) continues its bootstrap.
        let mid = dir(true);
        std::fs::write(mid.path().join("keel.toml"), "template = \"rust\"\n").unwrap();
        assert_eq!(choose(mid.path(), &a).unwrap().0, UpPath::Bootstrap);
        assert_eq!(choose(mid.path(), &ex).unwrap().0, UpPath::Upgrade);
    }

    #[test]
    fn upgrade_only_flags_are_refused_on_the_bootstrap_path() {
        let a = UpArgs {
            dry_run: true,
            ..UpArgs::default()
        };
        let e = choose(dir(false).path(), &a).unwrap_err();
        assert_eq!(e.exit_code(), 2);
        assert!(e.to_string().contains("--dry-run"), "{e}");
    }

    fn gate3(code: i32, data: &str) -> (StepResult, bool, Option<HumanStep>) {
        use crate::exec::{FakeRunner, Out};
        let body = format!(r#"{{"ok":true,"data":{data}}}"#);
        let r = FakeRunner::new().on(
            &["bosun", "--json", "gate-app", "advance"],
            Out::with(code, &body, ""),
        );
        gate_step(&r, Path::new("."))
    }

    fn gate(code: i32, data: &str) -> (StepResult, bool) {
        let (s, done, _) = gate3(code, data);
        (s, done)
    }

    #[test]
    fn pr_b_waiting_is_pending_with_an_approve_pr_b_item_not_done() {
        let (s, owner_done, h) = gate3(
            0,
            r#"{"step":"pr-b","pr":{"number":11,"url":"https://github.com/o/n/pull/11"}}"#,
        );
        assert_eq!(s.action, Action::Pending, "{s:?}");
        assert!(s.detail.contains("#11"), "{}", s.detail);
        assert!(
            owner_done,
            "the owner's run is finished; PR B is what waits"
        );
        let h = h.expect("a human item");
        assert_eq!(h.id, "approve-pr-b");
        assert!(
            h.title.contains("PR B") && h.title.contains("#11"),
            "{}",
            h.title
        );
        assert_eq!(h.url, "https://github.com/o/n/pull/11");
        let e = &crate::report::build_checklist(&[h], &[])[0];
        assert_eq!(e.device, "phone");
        // Done is done: no item.
        let (s, _, h) = gate3(0, r#"{"step":"done"}"#);
        assert_eq!(s.action, Action::Done);
        assert!(h.is_none());
    }

    #[test]
    fn mode_preset_reports_what_bosun_skipped_on_a_free_private_repo() {
        use crate::exec::{FakeRunner, Out};
        let body = r#"{"ok":true,"data":{"skipped":[{"step":"gate-app","reason":"local enforcement"},{"step":"rulesets","reason":"GitHub Free"}]}}"#;
        let r = FakeRunner::new().on(
            &["bosun", "--json", "migrate", "--to", "autonomous"],
            Out::ok(body),
        );
        let s = mode_step(&r, Path::new("."), "autonomous");
        assert_eq!(s.action, Action::Done);
        for w in ["gate-app (local enforcement)", "rulesets (GitHub Free)"] {
            assert!(s.detail.contains(w), "{w}: {}", s.detail);
        }
    }

    #[test]
    fn free_private_steps_are_reported_skipped_with_the_reason_and_the_pr_body_has_no_owner_line() {
        for id in ["gate-app", "owner"] {
            let s = free_private_skip(id);
            assert_eq!((s.action, s.id.as_str()), (Action::Ok, id));
            assert!(
                s.detail.contains("skipped") && s.detail.contains("bosun merge"),
                "{}",
                s.detail
            );
        }
        let n = body_note("0.25.0", "autonomous", true);
        assert!(n.contains("bosun enforcement --set local"), "{n}");
        assert!(
            n.contains("bosun merge") && n.contains("NOT enforced"),
            "{n}"
        );
        assert!(
            !n.contains("owner`") && !n.contains("keel@0.25.0 owner"),
            "{n}"
        );
    }

    #[test]
    fn enforcement_step_sets_local() {
        use crate::exec::{FakeRunner, Out};
        let env = |changed: bool| {
            Out::ok(&format!(
                r#"{{"ok":true,"data":{{"enforcement":"local","changed":{changed},"file":".bosun/bosun.toml"}}}}"#
            ))
        };
        let r = FakeRunner::new().on(
            &["bosun", "--json", "enforcement", "--set", "local"],
            env(true),
        );
        assert_eq!(
            enforcement_step(&r, Path::new("."), false).action,
            Action::Done
        );
        let r = FakeRunner::new().on(
            &["bosun", "--json", "enforcement", "--set", "local"],
            env(false),
        );
        assert_eq!(
            enforcement_step(&r, Path::new("."), false).action,
            Action::Ok
        );
        assert_eq!(
            enforcement_step(&r, Path::new("."), true).action,
            Action::WouldRun
        );
        let r = FakeRunner::new();
        assert_eq!(
            enforcement_step(&r, Path::new("."), false).action,
            Action::Failed
        );
    }

    #[test]
    fn settle_commits_what_a_step_wrote_and_pushes_it() {
        use crate::exec::{FakeRunner, Out};
        let r = FakeRunner::new()
            .on(
                &["git", "status", "--porcelain", "-z", "-uall"],
                Out::ok(" M .bosun/bosun.toml\0R  new name.txt\0old \"x\".txt\0"),
            )
            .on(
                &["git", "status", "--porcelain", "--"],
                Out::ok(" M .bosun/bosun.toml\n"),
            )
            .on(&["git", "add"], Out::ok(""))
            .on(&["git", "commit"], Out::ok(""))
            .on(&["git", "push"], Out::ok(""));
        settle(&r, Path::new("."), Some("keel/migrate-v1"), None, "m").unwrap();
        let l: Vec<String> = r.calls().iter().map(|c| c.line()).collect();
        assert!(
            l.iter()
                .any(|c| c == "git add -- .bosun/bosun.toml new name.txt"),
            "a rename's origin path never goes to `git add`: {l:?}"
        );
        assert!(
            l.iter()
                .any(|c| c == "git commit -m m -- .bosun/bosun.toml new name.txt old \"x\".txt"),
            "{l:?}"
        );
        assert!(
            l.iter().any(|c| c == "git push -u origin keel/migrate-v1"),
            "{l:?}"
        );
        // No branch to commit onto: an error, never a commit on the default branch.
        assert!(settle(&r, Path::new("."), None, None, "m").is_err());
        // A clean tree runs nothing more.
        let r = FakeRunner::new().on(
            &["git", "status", "--porcelain", "-z", "-uall"],
            Out::ok(""),
        );
        settle(&r, Path::new("."), None, None, "m").unwrap();
        assert_eq!(r.calls().len(), 1);
    }

    #[test]
    fn gate_step_reads_the_real_bosun_shape() {
        let (s, done) = gate(
            0,
            r#"{"dry_run":false,"app_id":1,"slug":"g","step":"pr-a","status":"advanced","steps":[],"left":[],"pr":{"number":10,"head_sha":"abc"}}"#,
        );
        assert_eq!(s.action, Action::Done);
        assert_eq!(s.detail, "pr-a: PR #10");
        assert!(!done);
        let (s, done) = gate(
            5,
            r#"{"step":"probe","status":"waiting","next":["hoist apply"]}"#,
        );
        assert_eq!(
            (s.action, s.detail.as_str(), done),
            (Action::Pending, "probe", false)
        );
        let (_, done) = gate(0, r#"{"step":"hoist-apply","pr":{"number":10}}"#);
        assert!(!done);
        let (s, done) = gate(0, r#"{"step":"pr-b","pr":{"number":11}}"#);
        assert!(done && s.detail.contains("#11"), "{s:?}");
        assert!(gate(0, r#"{"step":"done"}"#).1);
    }

    #[test]
    fn the_pr_body_names_every_step_and_the_owner_line() {
        let n = body_note("0.25.0", "autonomous", false);
        for s in [
            "preflight",
            "bosun migrate --to autonomous",
            "gate-app advance",
            "npx -y @keelstackhq/keel@0.25.0 owner",
        ] {
            assert!(n.contains(s), "{s}: {n}");
        }
        assert!(!body_note("0.25.0", "steady", false).contains("owner"));
    }

    #[test]
    fn a_bootstrap_report_gets_data_path_and_reason() {
        let r = Report {
            command: "up".into(),
            status: Status::Done,
            steps: vec![],
            human_step: None,
            exit_code: 0,
            items: vec![],
            checklist: vec![],
            verify: None,
        };
        let v: Value = serde_json::from_str(&render_json(
            &r,
            UpPath::Bootstrap,
            "no .splice/lock.toml: a new repo, bootstrap",
            None,
        ))
        .unwrap();
        assert_eq!(v["data"]["path"], "bootstrap");
        assert!(v["data"]["reason"].as_str().unwrap().contains("bootstrap"));
        assert_eq!(v["command"], "up");
    }

    #[test]
    fn the_finish_worktree_has_its_own_name_and_a_failure_names_its_cause() {
        let d = dir(false);
        let r = crate::exec::FakeRunner::new().on(
            &["git", "rev-parse", "--git-common-dir"],
            crate::exec::Out::ok(".git\n"),
        );
        let p = worktree_path(&r, d.path(), "finish").unwrap();
        assert!(p.ends_with("keel/up-finish"), "{p:?}");
        let p = worktree_path(&r, d.path(), "0.25.0").unwrap();
        assert!(p.ends_with("keel/up-v0.25.0"), "{p:?}");
        let token = crate::exec::Out::with(1, "", "bosun migrate: --finish needs GitHub\nmore");
        let msg = finish_failure(&token);
        assert!(
            msg.contains("exit 1") && msg.contains("--finish needs GitHub"),
            "{msg}"
        );
        let open = crate::exec::Out::with(3, "", "bosun migrate: PR #7 not merged yet");
        assert!(finish_failure(&open).contains("rerun after the PR merges"));
        let json = r#"{"version":1,"ok":false,"exit_code":1,"error":{"kind":"error","message":"--finish needs GitHub","fix":"export GITHUB_TOKEN"}}"#;
        let msg = finish_failure(&crate::exec::Out::with(1, json, ""));
        assert!(
            msg.contains("--finish needs GitHub (fix: export GITHUB_TOKEN)")
                && !msg.contains("{")
                && !msg.contains("rerun after the PR merges"),
            "{msg}"
        );
    }

    #[test]
    fn a_failed_pr_lookup_reuses_the_open_settings_branch() {
        let d = dir(false);
        let ok = crate::exec::Out::ok;
        // gh and the origin url lookups are unscripted (code 127): the lookup fails.
        let r = crate::exec::FakeRunner::new()
            .on(
                &["git", "ls-remote", "--symref", "origin", "HEAD"],
                ok("ref: refs/heads/main\tHEAD\n"),
            )
            .on(&["git", "fetch"], ok(""))
            .on(
                &["git", "ls-remote", "--heads", "origin"],
                ok("abc\trefs/heads/keel/settings\n"),
            )
            .on(&["git", "rev-parse", "--git-common-dir"], ok(".git\n"))
            .on(&["git", "worktree"], ok(""));
        let (_, _, branch, reuse) =
            open_default_worktree(&r, d.path(), "0.25.0", "keel/settings").unwrap();
        assert!(reuse && branch == "keel/settings", "{branch} {reuse}");
    }
}
