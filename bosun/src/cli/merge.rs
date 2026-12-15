//! `bosun merge <pr>` (spec D13 as amended by org decision D-019, §4): the orchestrator re-checks
//! every gate on the PR's current head, then merges with `sha = head`, so a push after the
//! checks makes GitHub refuse (exit 3). Without CI the gates are the ready summary, risk-check,
//! a clean verdict from another session (the owner's approval when gated) and main-open;
//! with CI they are the required checks. Every other agent merge path stays refused by the hook.

use std::path::Path;

use serde_json::json;

use crate::app::{App, default_branch, kill_switch, sync_merged};
use crate::cli::MergeArgs;
use crate::config::{CONFIG_FILE, CiProvider, Config};
use crate::core::approve::{is_orchestrator, parse_ready_summary};
use crate::core::glob::parse_all;
use crate::core::meta::linked_issues_in;
use crate::core::text::inert;
use crate::ctx::Origin;
use crate::gates::main_open::judge_local;
use crate::github::{Github, Pull};
use crate::output::{BosunError, CmdResult, Exit, Outcome};
use crate::time::Timestamp;

/// All GitHub calls of one `bosun merge` may take at least this long (the default of other
/// commands is 120 s): the gates and the merge make many calls.
const MERGE_BUDGET_SECS: u64 = 300;

/// The budget of `bosun merge` in seconds (0 = no limit), R1-04: an explicit
/// `BOSUN_HTTP_BUDGET_SECS` of 0 is no limit and a value above 300 wins; a smaller one is raised
/// to 300. Unset: no limit in CI (as for every command), else 300.
pub fn merge_budget(explicit: Option<&str>, ci: bool) -> u64 {
    match explicit.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(0) => 0,
        Some(s) => s.max(MERGE_BUDGET_SECS),
        None if ci => 0,
        None => MERGE_BUDGET_SECS,
    }
}

/// The first path the PR changes (old or new name) that a `[merge] keep_commits_when_changed`
/// glob of the default branch's config matches, as `(glob, path)`. Only the default branch's
/// config counts, never the PR head's (a PR must not switch its own merge method); an absent
/// config has no rule, an unparsable one is an error (fail closed).
pub(crate) fn keep_commits_match(
    gh: &dyn Github,
    pr: u64,
) -> Result<Option<(String, String)>, BosunError> {
    let text = gh.file_at(CONFIG_FILE, &crate::app::default_ref(gh)?)?;
    let Some(text) = text else {
        return Ok(None);
    };
    let config = Config::parse(&text, CONFIG_FILE).map_err(|e| {
        BosunError::error(
            format!("the default branch's {CONFIG_FILE} does not parse, so the merge method is unknown: {e}"),
            format!("fix {CONFIG_FILE} on the default branch, then run the command again"),
        )
    })?;
    let globs = parse_all(&config.merge.keep_commits_when_changed).unwrap_or_default();
    if globs.is_empty() {
        return Ok(None);
    }
    for f in gh.pull_files(pr)? {
        for path in std::iter::once(&f.filename).chain(f.previous_filename.as_ref()) {
            if let Some(g) = globs.iter().find(|g| g.matches(path)) {
                return Ok(Some((g.as_str().to_string(), path.clone())));
            }
        }
    }
    Ok(None)
}

/// The merge method and why: an explicit `--method` wins; else `merge` when the default
/// branch's `[merge] keep_commits_when_changed` matches a changed path; else `squash`.
fn choose_method(
    gh: &dyn Github,
    pr: u64,
    explicit: Option<&str>,
) -> Result<(String, String), BosunError> {
    if let Some(m) = explicit {
        return Ok((m.to_string(), format!("`--method {m}` was given")));
    }
    Ok(match keep_commits_match(gh, pr)? {
        Some((glob, path)) => (
            "merge".to_string(),
            format!(
                "PR #{pr} changes {} and the default branch's [merge] keep_commits_when_changed has {}: a merge commit keeps its commits",
                inert(&path, 200),
                inert(&glob, 200)
            ),
        ),
        None => (
            "squash".to_string(),
            "the default: no changed path matches the default branch's [merge] keep_commits_when_changed".to_string(),
        ),
    })
}

/// The repository setting that allows `method`.
fn method_setting(method: &str) -> &'static str {
    match method {
        "merge" => "Allow merge commits",
        "rebase" => "Allow rebase merging",
        _ => "Allow squash merging",
    }
}

pub fn run(dir: Option<&Path>, args: &MergeArgs) -> CmdResult {
    crate::ctx::trusted_identity()?;
    let app = App::load(dir)?;
    let gh = app.gh.as_ref();
    // The gates and the merge make many calls: the 120 s default budget is too short here.
    let ci = ["CI", "GITHUB_ACTIONS"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "false"));
    let explicit = std::env::var("BOSUN_HTTP_BUDGET_SECS").ok();
    gh.set_budget(Some(merge_budget(explicit.as_deref(), ci)));
    let pr = args.pr;
    kill_switch(gh)?;
    let session = &app.ctx.session;
    let members = crate::registry::load(gh)?
        .map(|(_, notes)| crate::core::lease::members(&notes))
        .unwrap_or_default();
    // Outside the cloud the env flag marks a child; in the cloud the registry does (spawn record).
    let child = crate::ctx::child_flag();
    if app.ctx.origin == Origin::Spawned
        || child
        || !is_orchestrator(&members, session, app.ctx.now)
    {
        // A root session (no parent, not spawned) whose record merely lapsed rejoins; anything
        // else hands the PR to the orchestrator.
        let lapsed_root = app.ctx.origin != Origin::Spawned
            && !child
            && !is_orchestrator(&members, session, app.ctx.now)
            && is_orchestrator(&members, session, Timestamp(i64::MIN));
        if lapsed_root {
            return Err(BosunError::needs_human(
                format!(
                    "the registry record of session {} expired; only an orchestrator merges (spec D13)",
                    crate::core::text::inert(session, 80)
                ),
                format!("run `bosun join` to renew the record, then rerun `bosun merge {pr}`"),
            ));
        }
        return Err(BosunError::needs_human(
            format!(
                "session {} is not an orchestrator in the registry; only an orchestrator merges (spec D13)",
                crate::core::text::inert(session, 80)
            ),
            format!(
                "hand PR #{pr} to the orchestrator with `bosun handoff-pr`; it runs `bosun merge {pr}`"
            ),
        ));
    }
    let pull = gh.get_pull(pr)?.ok_or_else(|| {
        BosunError::error(format!("PR #{pr} does not exist"), "check the PR number")
    })?;
    // Only a merge into the default branch lands a task (as `bosun pr` counts it), and the gates
    // (main-open, required checks) judge that branch.
    let base = default_branch(gh)?;
    if pull.base_ref != base {
        return Err(BosunError::conflict(
            format!(
                "PR #{pr} targets {}, not the default branch {base}; nothing was merged",
                pull.base_ref
            ),
            format!(
                "merge its base PR first and retarget PR #{pr} to {base}, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    if pull.merged {
        let tasks = sync_tasks(&app, &pull)?;
        return Ok(Outcome::data(json!({
            "pr": pr, "head_sha": pull.head_sha, "merged": true, "already_merged": true, "tasks": tasks,
        })));
    }
    if pull.state != "open" {
        return Err(BosunError::conflict(
            format!("PR #{pr} is closed and not merged"),
            "reopen it, or name an open PR",
        ));
    }
    let provider = super::pr_no_ci::provider_default(gh)?;
    let local = super::pr_no_ci::local_default(gh)?;
    let head = pull.head_sha.clone();
    if local {
        // Free-private with a CI provider: no ruleset enforces the checks, so merge does.
        if provider != CiProvider::None {
            check_local_ci(gh, &pull, &base)?;
        }
        check_no_ci(&app, &pull)?;
    } else {
        check_ci(gh, &pull, &base)?;
    }
    // The gates ran the head's code for a while: a halt or a red main since the start of the
    // command still stops the merge (exit 4).
    kill_switch(gh)?;
    let main = judge_local(gh, &pull, &crate::gates::main_open::main_state(gh)?)?;
    if !main.pass {
        return Err(BosunError::halted(
            main.description,
            format!(
                "fix main with a bosun:kind/mainfix PR, or wait for main-red to close, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    let (method, method_why) = choose_method(gh, pr, args.method.as_deref())?;
    gh.merge_pull(pr, &head, &method)
        .map_err(|e| match e.exit {
            _ if http_status(&e.message, 405)
                && e.message.to_lowercase().contains("not allowed") =>
            {
                let setting = method_setting(&method);
                BosunError::needs_human(
                    e.message,
                    format!(
                        "nothing was merged: the repository does not allow the {method} method ({method_why}); the owner turns on \"{setting}\" in the repository settings (General > Pull Requests), then rerun `bosun merge {pr}`"
                    ),
                )
                .with_data(json!({"pr": pr, "head_sha": head, "method": method}))
            }
            Exit::Conflict => e,
            _ if http_status(&e.message, 403) => BosunError::needs_human(
                e.message,
                format!("this session cannot merge through the API: the owner taps Merge on PR #{pr} (head {head}) in the GitHub app"),
            ),
            _ => e,
        })?;
    let mut fresh = pull.clone();
    fresh.merged = true;
    let tasks = sync_tasks(&app, &fresh)?;
    Ok(Outcome::data(json!({
        "pr": pr, "head_sha": head, "merged": true, "method": method, "method_why": method_why,
        "ci_provider": if provider == CiProvider::None { "none" } else { "ci" },
        "enforcement": if local { "local" } else { "github" }, "tasks": tasks,
    })))
}

/// No CI: a writer's ready summary for this head, then the same local checks `pr --ready` ran,
/// re-run now (the owner's approval may have come after the summary).
fn check_no_ci(app: &App, pull: &Pull) -> Result<(), BosunError> {
    let gh = app.gh.as_ref();
    let (pr, head) = (pull.number, pull.head_sha.as_str());
    let mut stale = false;
    let mut found = false;
    for c in gh.list_comments(pr)?.iter().rev() {
        if !c.body.starts_with("/bosun ready ") {
            continue;
        }
        if !matches!(gh.permission(&c.user)?.as_deref(), Some("admin" | "write")) {
            continue;
        }
        if parse_ready_summary(&c.body, head) {
            found = true;
            break;
        }
        stale = true;
    }
    if !found {
        let fix = format!(
            "the author's session pushes nothing more and reruns `bosun pr <task> --ready` on head {head}, then rerun `bosun merge {pr}`"
        );
        return Err(if stale {
            BosunError::conflict(
                format!(
                    "PR #{pr} head moved to {head} after its ready summary; nothing was merged"
                ),
                fix,
            )
        } else {
            BosunError::needs_human(
                format!("PR #{pr} has no ready summary for head {head}"),
                fix,
            )
        });
    }
    // The summary only shows the head did not move (any writer can post one).
    super::risk_check::evaluate_local(app, pull)?;
    if super::pr_no_ci::clean_by_other(app, pull)?.is_empty() {
        return Err(BosunError::needs_human(
            format!("PR #{pr} has no clean verdict on head {head} from another session"),
            format!(
                "a reviewer session runs `bosun review-pack {pr}` and posts `bosun verdict comment --from - --sign-key <reviewer.pem>`, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    let main = judge_local(gh, pull, &crate::gates::main_open::main_state(gh)?)?;
    if !main.pass {
        return Err(BosunError::halted(
            main.description,
            format!(
                "fix main with a bosun:kind/mainfix PR, or wait for main-red to close, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    // Last: running the gates executes the head's code, so only a head the owner's rules, a signed
    // verdict and main-open already let through gets there. Stamp files are never trusted: the
    // base's required gates run on a worktree of the exact head.
    super::merge_gates::verify(app, pull)?;
    // The gates took a while: an owner hold or a withdrawn approval that landed meanwhile, or a
    // verdict that no longer counts, stops the merge. The same checks as above, judged afresh.
    super::risk_check::evaluate_local(app, pull)?;
    if super::pr_no_ci::clean_by_other(app, pull)?.is_empty() {
        return Err(BosunError::needs_human(
            format!("PR #{pr} has no clean verdict on head {head} from another session"),
            format!(
                "a reviewer session posts a fresh signed verdict, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    let main = judge_local(gh, pull, &crate::gates::main_open::main_state(gh)?)?;
    if !main.pass {
        return Err(BosunError::halted(
            main.description,
            format!(
                "fix main with a bosun:kind/mainfix PR, or wait for main-red to close, then rerun `bosun merge {pr}`"
            ),
        ));
    }
    Ok(())
}

/// Free-private with CI (`[ci] enforcement = "local"`): GitHub enforces nothing, so every required
/// check that CI posts (the same list as the github path, without bosun's own gates, which
/// `check_no_ci` judges locally) must be `success` on the exact head: red, pending or missing
/// refuses the merge (exit 1).
fn check_local_ci(gh: &dyn Github, pull: &Pull, base: &str) -> Result<(), BosunError> {
    let (pr, head) = (pull.number, pull.head_sha.as_str());
    let mut states = trusted_check_states(gh, base, head)?;
    states.retain(|(ctx, state)| {
        state != "success" && !super::pr::GATE_CONTEXTS.contains(&ctx.as_str())
    });
    if states.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = states.iter().map(|(c, s)| format!("{c} {s}")).collect();
    Err(BosunError::error(
        format!(
            "PR #{pr} head {head} has no green CI (enforcement is local): {}; nothing was merged",
            list.join(", ")
        ),
        format!("wait for CI on head {head} (`bosun wait --pr {pr}`) or fix the failing checks, then rerun `bosun merge {pr}`; only a check run of the GitHub Actions App (id 15368) or of the App hoist.toml pins, or a status by github-actions[bot], counts (`missing` may be a check from another creator)"),
    )
    .with_data(json!({"pr": pr, "head_sha": head, "pending_checks": list})))
}

/// `(context, state)` of every required check on `head` as `check_states` reads them, except that
/// nothing pins the source in local mode, so a check counts only when it comes from GitHub
/// Actions (check run of app 15368, or a status by `github-actions[bot]`) or, for an entry of
/// hoist.toml `required_checks` that pins an `app` / `integration_id`, from that App's check run.
/// Anything else (a status or run another creator posted under the name) is `missing`.
fn trusted_check_states(
    gh: &dyn Github,
    base: &str,
    head: &str,
) -> Result<Vec<(String, String)>, BosunError> {
    use crate::core::checks::{CheckSource, hoist_required_sources};
    let pins = gh
        .file_at("hoist.toml", base)?
        .and_then(|t| hoist_required_sources(&t))
        .unwrap_or_default();
    let statuses = gh.statuses(head)?;
    let runs = gh.check_runs(head)?;
    Ok(super::pr::required(gh, base)?
        .into_iter()
        .map(|ctx| {
            let source = pins
                .iter()
                .find(|c| c.context == ctx)
                .map_or(CheckSource::Any, |c| c.source.clone());
            let st: Vec<_> = statuses
                .iter()
                .filter(|s| {
                    source == CheckSource::Any && s.creator == crate::core::approve::TRUSTED_CREATOR
                })
                .cloned()
                .collect();
            let rs: Vec<_> = runs
                .iter()
                .filter(|r| match &source {
                    CheckSource::Any => r.app_id == 15368,
                    CheckSource::App(slug) => &r.app == slug,
                    CheckSource::Integration(id) => r.app_id == *id,
                })
                .cloned()
                .collect();
            let state = super::pr::check_state(&st, &rs, &ctx);
            (ctx, state)
        })
        .collect())
}

/// With CI: every required check green on the head, `risk-check` and `review-verdict` posted
/// by GitHub Actions (the case where GitHub cannot turn on auto-merge: already clean).
fn check_ci(gh: &dyn Github, pull: &Pull, base: &str) -> Result<(), BosunError> {
    let (pr, head) = (pull.number, pull.head_sha.as_str());
    let mut bad = super::pr::not_green(gh, base, head)?;
    for (ctx, state) in super::pr::merge_gates(gh, head)? {
        if state != "success" && !bad.iter().any(|b| b.0 == ctx) {
            bad.push((ctx, state));
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = bad.iter().map(|(c, s)| format!("{c} {s}")).collect();
    Err(BosunError::needs_human(
        format!("PR #{pr} head {head} is not green: {}", list.join(", ")),
        format!("`bosun wait --pr {pr}` until the checks pass (the owner approves a gated PR first), then rerun `bosun merge {pr}`"),
    )
    .with_data(json!({"pr": pr, "head_sha": head, "pending_checks": list})))
}

/// Move every linked task to merged and end its leases (as `bosun pr` does for a merged PR).
fn sync_tasks(app: &App, pull: &Pull) -> Result<Vec<u64>, BosunError> {
    let gh = app.gh.as_ref();
    let mut moved = Vec::new();
    for n in linked_issues_in(&pull.body, &app.ctx.repo.to_string()) {
        if let Some(issue) = gh.get_issue(n)?
            && sync_merged(gh, n, &issue, None)?
        {
            moved.push(n);
        }
    }
    Ok(moved)
}

/// Whether a GitHub error message (`GitHub PUT <path>: <status> <message>`, trimmed) names `status`.
pub(crate) fn http_status(message: &str, status: u16) -> bool {
    let code = format!(": {status}");
    message.contains(&format!("{code} ")) || message.ends_with(&code)
}
