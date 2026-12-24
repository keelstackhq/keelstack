//! `bosun risk-check <pr>`: judge a PR with the risk rules of its base branch (spec section 8).
//! The rules, the owners and the manifests at base are read at the base SHA, never from the head.

use std::path::Path;

use serde_json::json;

use super::RiskCheckArgs;
use super::carry_over::{
    candidates, carry_approval_in, carry_verdict_in, has_verdict, is_verdict,
    unreadable_withdrawers,
};
use super::verdict::{APPROVABLE, CONTEXT as VERDICT, apply as apply_verdict, neutral_refusal};
use crate::app::{
    App, Result, default_branch, default_ref, halt_reason, owner_view, task_meta, trusted_notes,
};
use crate::config::{CONFIG_FILE, Config};
use crate::core::approve::{
    APPROVERS_PATH, ApproverKey, Form, OrchestratorCase, Policy, Role, orchestrator_counts,
    parse_approvers, signature_lines, signed_message, signed_message_autonomous,
    signed_message_bootstrap, signed_message_v2, trust_files_changed_in, verify_ed25519,
};
use crate::core::lease::leases_of;
use crate::core::meta::{closing_issues_in, linked_issues_in, task_pr_lead};
use crate::core::records::Record;
use crate::core::risk::{
    self, Approval, ChangedFile, FileView, OWNER_TEAM_FIX, OwnerView, Rules, added_lines,
    apply_floor, capability_labels, clean_verdicts_in, comment_approves, evaluate, lease_sessions,
    new_dependencies, parse_owners_in, plain, replace_note, requirement, risk_note, two_verdicts,
    unseen_diff,
};
use crate::core::touch::{Changed, outside, plan_tick_file};
use crate::core::trailers::author_sessions;
use crate::core::verdict::{Verdict, bot_verdict_json, comment_json, effective};
use crate::core::weaken;
use crate::ctx::{Ctx, RepoId};
use crate::gates::{adapters, ts};
use crate::github::gate::GateWriter;
use crate::github::{Comment, Github, Issue, PrFile, Pull, Review, b64};
use crate::output::{BosunError, CmdResult, Exit, Outcome};
use crate::time::{Timestamp, parse_rfc3339};

const RULES_PATH: &str = ".bosun/risk.toml";
pub const OWNERS_PATH: &str = "governance/owners.toml";
const CONTEXT: &str = "risk-check";
/// A base with this file carries bosun's own approval code, which is then critical too.
pub(crate) const BOSUN_CODE_MARKER: &str = "src/cli/risk_check.rs";

/// Owner logins from `governance/owners.toml` at `git_ref`: the listed users and the readable
/// members of the listed teams (spec §16); empty when the file is missing.
pub fn owner_logins(gh: &dyn Github, git_ref: &str) -> Result<Vec<String>> {
    Ok(owner_view(gh, git_ref)?.logins())
}

/// Slack IDs of the owners in `governance/owners.toml` at `git_ref`; empty when none is set.
pub fn owner_slack_ids(gh: &dyn Github, git_ref: &str) -> Result<Vec<String>> {
    let Some(text) = gh.file_at(OWNERS_PATH, git_ref)? else {
        return Ok(Vec::new());
    };
    let owners = parse_owners_in(&text, gh.repo_owner()).map_err(|e| {
        BosunError::error(
            e,
            format!("fix {OWNERS_PATH}: one `[[owner]]` table with `github = \"login\"` per owner"),
        )
    })?;
    Ok(owners.into_iter().filter_map(|o| o.slack).collect())
}

pub(crate) fn is_manifest(path: &str) -> bool {
    matches!(
        path.rsplit('/').next(),
        Some("Cargo.toml" | "package.json" | "pnpm-workspace.yaml")
    )
}

pub fn run(dir: Option<&Path>, args: &RiskCheckArgs) -> CmdResult {
    let Some(n) = args.pr.filter(|_| !args.local) else {
        return super::risk_local::run(dir);
    };
    let app = App::load(dir)?;
    let gh = app.gh.as_ref();
    let pull = gh.get_pull(n)?.ok_or_else(|| {
        BosunError::error(
            format!("PR #{n} does not exist"),
            "check the number; `gh pr list` lists the open PRs",
        )
    })?;
    let w = GateWriter::for_ctx(gh, &app.ctx).dry(args.dry_run);
    // In flight, a required check is pending, so auto-merge waits for this run's verdict.
    if let Err(e) = w.post(&pull.head_sha, CONTEXT, "pending", PENDING) {
        eprintln!(
            "bosun: risk-check: cannot post the pending status: {}",
            e.message
        );
    }
    // Checks mode without the ruleset pins (spec §15 step 7 before step 6): fail closed.
    let pinned = match crate::github::gate::trusted_app_id() {
        Some(id) => crate::github::gate::require_pinned(gh, id),
        None => Ok(()),
    };
    let out = pinned.and_then(|()| judge(app.gh.as_ref(), &app.ctx, Some(&app), &w, pull.clone()));
    // A run that cannot finish must not leave `pending` behind (exit 5 posted its verdict).
    if out.as_ref().is_err_and(|e| e.exit != Exit::NeedsHuman) {
        // The cleanup write must not fail on the time budget that stopped the run.
        gh.set_budget(None);
        _ = w.post(&pull.head_sha, CONTEXT, "error", UNFINISHED);
    }
    if args.dry_run {
        return match out {
            Ok(mut o) => {
                o.data["dry_run"] = json!(true);
                Ok(o)
            }
            Err(mut e) => {
                if let Some(d) = e.data.as_mut().filter(|d| d.is_object()) {
                    d["dry_run"] = json!(true);
                }
                Err(e)
            }
        };
    }
    out
}

const PENDING: &str = "risk-check is judging this head";
const UNFINISHED: &str = "risk-check could not finish; fix the error and re-run the risk workflow";

/// R-weaken evidence (spec §8): gate files compared at base and head, diffs, deleted or thinned
/// tests. Deduplicated, in file order.
/// Whether the plan file at `base` rates the task bound to issue `n` (a trusted `bind` record)
/// `risk: high`. No bind (or only the pseudo-task `P`): no. A bind whose plan is missing or unparsable at base: an error.
fn bound_task_is_high(gh: &dyn Github, n: u64, base: &str) -> Result<bool> {
    // A read error fails the check: never a silent "not high".
    for (_, r) in crate::cli::budget::binds_of(gh, n)? {
        if let Record::Bind {
            plan,
            item,
            task: Some(t),
            ..
        } = r
        {
            // The pseudo-task P is a plan's own issue: it has no task entry, so normal risk.
            if t == "P" {
                continue;
            }
            // The bind names this plan: if it cannot be read at the base, the task's risk is
            // unknown, and a plan an author deleted or broke must not read as "not high".
            let unknown = |why: &str| {
                BosunError::error(
                    format!("plan {plan} {why} at {base}, so the risk of task #{n} is unknown"),
                    format!(
                        "restore {plan} on the base branch (or fix its syntax), then re-run the risk workflow"
                    ),
                )
            };
            let Some(text) = gh.file_at(&plan, base)? else {
                return Err(unknown("is missing"));
            };
            let Ok(parsed) = crate::core::plan::parse(&text) else {
                return Err(unknown("does not parse"));
            };
            let mut tasks = (parsed.items.iter())
                .filter(|i| i.id == item)
                .flat_map(|i| &i.tasks)
                .filter(|x| x.id == t)
                .peekable();
            if tasks.peek().is_none() {
                return Err(unknown("has no such task"));
            }
            return Ok(tasks.any(|x| x.risk == "high"));
        }
    }
    Ok(false)
}

/// A task is a one-off (the size cap and `R-oneoff-size` apply) unless it is planned: the issue
/// has no `bosun:source/oneoff` label, its marker does not say `oneoff`, and the marker's item
/// holds the marker's task in a plan file on `base`. The plan files read are the ones trusted
/// binds name plus `plans/<project>.md`; the body is the agent's, so it can only make a task more
/// of a one-off. A plan that is missing or does not parse leaves the task a one-off (fail closed).
pub(crate) fn is_one_off(
    gh: &dyn Github,
    issue: &Issue,
    meta: &crate::core::meta::TaskMeta,
    base: &str,
    project: &str,
) -> Result<bool> {
    use crate::core::shape::{ONE_OFF_ITEM, ONE_OFF_LABEL};
    if meta.item == ONE_OFF_ITEM || issue.labels.iter().any(|l| l == ONE_OFF_LABEL) {
        return Ok(true);
    }
    let mut plans = vec![format!("plans/{project}.md")];
    for (_, r) in crate::cli::budget::binds_of(gh, issue.number)? {
        if let Record::Bind { plan, .. } = r {
            let plan = plan.trim_start_matches("./").to_string();
            if !plans.contains(&plan) {
                plans.push(plan);
            }
        }
    }
    for plan in plans {
        let parsed = gh
            .file_at(&plan, base)?
            .and_then(|text| crate::core::plan::parse(&text).ok());
        let planned = parsed.is_some_and(|p| {
            (p.items.iter())
                .filter(|i| i.id == meta.item)
                .flat_map(|i| &i.tasks)
                .any(|x| x.id == meta.task)
        });
        if planned {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where R-weaken reads files: GitHub (a PR) or the local git (`--local`).
pub(crate) trait Files {
    /// The text of `path` at `at`; `None` when it is not there.
    fn read(&self, path: &str, at: &str) -> Result<Option<String>>;
    /// Every file path at `at`; `None` when it cannot be listed whole.
    fn paths(&self, at: &str) -> Option<Vec<String>>;
}

struct Remote<'a>(&'a dyn Github);

impl Files for Remote<'_> {
    fn read(&self, path: &str, at: &str) -> Result<Option<String>> {
        self.0.file_at(path, at)
    }
    fn paths(&self, at: &str) -> Option<Vec<String>> {
        let t = self.0.tree(at).ok()?.filter(|t| !t.truncated)?;
        Some(
            t.entries
                .into_iter()
                .filter(|e| e.kind == "blob")
                .map(|e| e.path)
                .collect(),
        )
    }
}

pub(crate) fn weaken_findings(
    gh: &dyn Github,
    pr_files: &[PrFile],
    base: &str,
    head: &str,
) -> Result<Vec<String>> {
    weaken_from(&Remote(gh), pr_files, base, head)
}

/// The changed Rust files that are test code, where a lone `dead_code` allow is no finding:
/// a Cargo `tests/` file no `#[path]` pulls in, or a file only `#[cfg(test)] #[path]` mods pull
/// in. The mods are read at `base` from every Rust file outside Cargo `tests/` (at most 300).
/// None when the PR adds or changes a `#[path]` line or hides a Rust diff, or a read fails.
fn test_code(src: &dyn Files, files: &[PrFile], base: &str) -> Vec<String> {
    let adds = |f: &&PrFile| {
        let ins = f.patch.as_deref().map(|p| weaken::split_patch(p).1);
        ins.is_some_and(|i| i.iter().any(|l| weaken::dead_code_allow(l)))
    };
    let wanted: Vec<&str> = (files.iter().filter(adds))
        .filter(|f| f.filename.ends_with(".rs"))
        .map(|f| f.filename.as_str())
        .collect();
    let patches: Vec<(&str, Option<&str>)> = (files.iter())
        .map(|f| (f.filename.as_str(), f.patch.as_deref()))
        .collect();
    if wanted.is_empty() || !risk::path_attributes(&patches).is_empty() {
        return Vec::new();
    }
    let Some(paths) = src.paths(base) else {
        return Vec::new();
    };
    let rs: Vec<&String> = (paths.iter())
        .filter(|p| p.ends_with(".rs") && !weaken::cargo_test_file(p))
        .collect();
    let mut mods = Vec::new();
    for p in rs.iter().take(if rs.len() > 300 { 0 } else { 300 }) {
        match src.read(p, base) {
            Ok(Some(t)) => mods.extend(weaken::path_mods(p, &t)),
            _ => return Vec::new(),
        }
    }
    if rs.len() > 300 || mods.iter().any(|(m, _)| m == "?") {
        return Vec::new();
    }
    let by = |f: &str, test: bool| mods.iter().any(|(m, t)| m == f && *t == test);
    (wanted.into_iter())
        .filter(|f| match weaken::cargo_test_file(f) {
            true => !by(f, true) && !by(f, false),
            false => by(f, true) && !by(f, false),
        })
        .map(String::from)
        .collect()
}

pub(crate) fn weaken_from(
    src: &dyn Files,
    pr_files: &[PrFile],
    base: &str,
    head: &str,
) -> Result<Vec<String>> {
    let test_files = test_code(src, pr_files, base);
    let patches = || {
        pr_files
            .iter()
            .filter_map(|f| Some((&f.filename, f.patch.as_deref()?)))
    };
    let added: Vec<String> = patches()
        .flat_map(|(n, p)| weaken::ci_commands(n, p).1)
        .collect();
    let mut out = Vec::new();
    for f in pr_files {
        let p = f.patch.as_deref();
        out.extend(
            p.map(|p| {
                let n = &f.filename;
                let test = test_files.contains(n);
                weaken::code_findings(n, p, &added, test)
            })
            .unwrap_or_default(),
        );
        // Each side of a rename on its own: the path left behind falls back to its built-in (or
        // nothing), the new path is judged against what it replaces, never the moved file.
        let prev = f.previous_filename.as_deref().filter(|p| *p != f.filename);
        for (path, here) in [
            (f.filename.as_str(), true),
            (prev.unwrap_or_default(), false),
        ] {
            if path.is_empty() || !weaken::reads_text(path) {
                continue;
            }
            let at_base = f.status != "added" && !(here && prev.is_some());
            let old = match at_base {
                true => src.read(path, base)?,
                false => builtin_base(path).map(str::to_string),
            };
            let new = match here && f.status != "removed" {
                true => src.read(path, head)?,
                false => builtin_base(path).map(str::to_string),
            };
            out.extend(weaken::text_findings(path, old.as_deref(), new.as_deref()));
        }
    }
    out.extend(test_findings(src, pr_files, base, head)?);
    let mut seen = std::collections::HashSet::new();
    out.retain(|s| seen.insert(s.clone()));
    // ASCII arrows: `→` comes out garbled where a terminal or log is not UTF-8.
    Ok(out.into_iter().map(|s| s.replace('→', "->")).collect())
}

/// The built-in file a new `.bosun/risk.toml` or `.bosun/profiles/<name>.toml` replaces.
fn builtin_base(path: &str) -> Option<&'static str> {
    if path == RULES_PATH {
        return Some(risk::DEFAULT_RULES);
    }
    let name = path
        .strip_prefix(".bosun/profiles/")?
        .strip_suffix(".toml")?;
    crate::gates::profile::builtin(name)
}

/// Test counts over whole files at base and head, totalled over the PR so moving tests between
/// files is no loss: tests, assertions, skips, `.only` and `cfg` switch-offs, as test-integrity
/// counts them. A file counts only where it runs: a Rust test file under a `src/` or `tests/`
/// root, a TS/JS test file. Also every deleted test file.
fn test_findings(src: &dyn Files, files: &[PrFile], base: &str, head: &str) -> Result<Vec<String>> {
    let (mut out, mut c) = (Vec::new(), [[0usize; 5]; 2]);
    let mut lists: [std::collections::BTreeMap<String, Vec<String>>; 2] = Default::default();
    // A cap on reads: past it the owner judges, no quota is burnt and nothing errors.
    let many = files.iter().filter(|f| code_file(&f.filename)).count();
    if many > 100 {
        return Ok(vec![format!(
            "tests not counted: {many} code files; the owner judges"
        )]);
    }
    for f in files {
        let n = &f.filename;
        let prev = f.previous_filename.as_deref().unwrap_or(n);
        if f.status == "removed" && code_file(n) && risk::test_path(n) {
            out.push(format!("{n}: test file present → (deleted)"));
        }
        let sides = [
            (prev, base, f.status != "added"),
            (n.as_str(), head, f.status != "removed"),
        ];
        for (side, (path, at, exists)) in sides.into_iter().enumerate() {
            if !exists || !code_file(path) {
                continue;
            }
            match src.read(path, at) {
                Ok(Some(t)) if t.len() <= 1 << 20 => {
                    let r = test_counts(path, &t);
                    (0..5).for_each(|i| c[side][i] += r[i]);
                    if path.to_ascii_lowercase().ends_with(".rs") {
                        for (k, v) in weaken::allowed_lists(&t) {
                            lists[side].entry(k).or_default().extend(v);
                        }
                    }
                }
                Ok(None) => {}
                _ => out.push(format!(
                    "{path}: tests not counted (unreadable or over 1 MB); the owner judges"
                )),
            }
        }
    }
    out.extend(weaken::allowed_findings(&lists[0], &lists[1]));
    let names = ["tests", "assertions", "skips", "only", "cfg switch-offs"];
    for (i, what) in names.iter().enumerate() {
        let (o, n) = (c[0][i], c[1][i]);
        if if i < 2 { n < o } else { n > o } {
            out.push(format!("{what} (all files) {o} → {n}"));
        }
    }
    Ok(out)
}

fn code_file(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let exts = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts",
    ];
    exts.iter().any(|e| p.ends_with(e))
}

/// `[tests, assertions, skips, only, cfg switch-offs]` of a file that runs, else zeros.
fn test_counts(path: &str, text: &str) -> [usize; 5] {
    let p = path.to_ascii_lowercase();
    if p.ends_with(".rs") {
        // What Cargo builds: inline tests under `src/`, `tests/*.rs` and `tests/<dir>/main.rs`.
        let segs: Vec<&str> = p.split('/').collect();
        // `src/` of a crate, not one under tests, examples, fixtures or vendored code.
        let src = segs.iter().position(|s| *s == "src").is_some_and(|i| {
            let not = [
                "tests", "examples", "benches", "fixtures", "vendor", "target", "docs",
            ];
            !segs[..i].iter().any(|s| not.contains(s))
        });
        let built = src
            || (segs.iter().rposition(|s| *s == "tests"))
                .is_some_and(|i| matches!(&segs[i + 1..], [_] | [_, "main.rs"]));
        let text = weaken::strip_block_comments(text);
        if !built || !adapters::is_test_file(&p, &text) {
            return [0; 5];
        }
        let off = text.lines().filter(|l| weaken::cfg_off(l)).count();
        return [
            adapters::test_count(&text),
            adapters::assertions(&text),
            adapters::pending_markers(&text).len(),
            0,
            off,
        ];
    }
    if !ts::is_test_file(&p) {
        return [0; 5];
    }
    [
        ts::test_count(text),
        ts::assertions(text),
        ts::pending_markers(text).len(),
        ts::only_count(text),
        0,
    ]
}

/// No-CI mode (spec §4): judge `pull` as the risk workflow would, with a writer that posts nothing.
pub fn evaluate_local(app: &App, pull: &Pull) -> CmdResult {
    evaluate_with(app.gh.as_ref(), &app.ctx, pull)
}

/// As [`evaluate_local`] with the client and context apart (the approve board has no `App`).
pub fn evaluate_with(gh: &dyn Github, ctx: &Ctx, pull: &Pull) -> CmdResult {
    let w = GateWriter::statuses(gh).dry(true);
    judge(gh, ctx, None, &w, pull.clone())
}

/// `app` is `None` for a local judge (no `App`, and its writer is dry): no verdict re-apply.
fn judge(gh: &dyn Github, ctx: &Ctx, app: Option<&App>, w: &GateWriter, pull: Pull) -> CmdResult {
    let n = pull.number;
    let (base, head) = (pull.base_sha.as_str(), pull.head_sha.as_str());

    let roots = code_roots(&Remote(gh), base)?;
    let rules = rules_rooted(&Remote(gh), base, &roots)?;

    let pr_files = gh.pull_files(n)?;
    // A plan file that only ticks checkboxes (spec §8) is no change for the rules.
    let files: Vec<ChangedFile> = pr_files
        .iter()
        .filter(|f| {
            !plan_tick_file(
                &f.filename,
                &f.status,
                f.previous_filename.as_deref(),
                f.patch.as_deref(),
            )
        })
        .map(|f| ChangedFile {
            path: f.filename.clone(),
            previous_path: f.previous_filename.clone(),
            added_lines: f.patch.as_deref().map(added_lines).unwrap_or_default(),
        })
        .collect();

    let mut manifests = Vec::new();
    for f in pr_files.iter().filter(|f| is_manifest(&f.filename)) {
        let old_path = f.previous_filename.as_deref().unwrap_or(&f.filename);
        let old = if f.status == "added" {
            None
        } else {
            gh.file_at(old_path, base)?
        };
        let new = if f.status == "removed" {
            None
        } else {
            gh.file_at(&f.filename, head)?
        };
        manifests.push((f.filename.clone(), old, new));
    }
    let new_deps = new_dependencies(&manifests);
    let findings = weaken_findings(gh, &pr_files, base, head)?;

    let mut capabilities = capability_labels(&pull.labels);
    if !findings.is_empty() {
        capabilities.push(weaken::CAPABILITY.into());
    }
    // Every linked issue counts: the agent writes the PR body, so a decoy first link must not
    // hide the real task's capabilities.
    let mut task = None;
    // Every task the PR closes: a bundle's lease warning reads all of their leases.
    let mut tasks: Vec<u64> = Vec::new();
    let mut plan_high = Vec::new();
    let mut one_off = false;
    // D-021: gated work may bundle, so every task the PR closes counts for R-plan: links in the
    // body, and closing refs in the title and commit messages (GitHub reads all three). A
    // commit list cut at GitHub's cap (the author can pad it) fails closed to the owner.
    let repo = ctx.repo.to_string();
    let mut linked = linked_issues_in(&pull.body, &repo);
    let (extra, incomplete) = closing_refs_outside_body(gh, &pull, &repo)?;
    for n in extra {
        if !linked.contains(&n) {
            linked.push(n);
        }
    }
    // Fails closed (#49): a cut or unreadable commit list sends the PR to the owner.
    let unread = incomplete;

    for i in linked {
        let issue = gh.get_issue(i)?;
        let meta = issue.as_ref().and_then(task_meta);
        // The body is the author's: it can only add. The plan file on the base, reached through
        // the trusted bind (plan, item, task), is the authority, also when the body has no task
        // block at all.
        let high = meta.as_ref().is_some_and(|m| m.risk == "high")
            || (issue.is_some() && bound_task_is_high(gh, i, base)?);
        if high {
            plan_high.push(format!("#{i} is `risk: high` in the plan"));
        }
        if let (Some(meta), Some(issue)) = (meta, issue.as_ref()) {
            one_off |= is_one_off(gh, issue, &meta, base, &ctx.config.project)?;
            capabilities.extend(meta.capabilities);
            task.get_or_insert(i);
            tasks.push(i);
        }
    }

    let mut matches = evaluate(&rules, &files, &new_deps, &capabilities);
    // The plan rates a task high on more than paths (D-021: owner approval stays); the PR never rates lower.
    if !plan_high.is_empty() {
        matches.push(risk::Match {
            rule: "R-plan".into(),
            why: "the linked task is `risk: high` in the plan, so the owner decides".into(),
            approval: Approval::Owner,
            evidence: plan_high,
        });
    }
    if let Some(why) = unread {
        matches.push(risk::Match {
            rule: "R-plan".into(),
            why: "the PR's commit messages could not all be read, so a closing ref to a `risk: high` task cannot be ruled out: the owner decides".into(),
            approval: Approval::Owner,
            evidence: vec![why],
        });
    }
    let lines: u64 = pr_files.iter().map(|f| f.additions + f.deletions).sum();
    matches.extend(risk::oneoff_size_match(one_off, lines));
    // Built in: a weakening is R-weaken and the owner's, whatever the repo's rules say (a repo
    // rule with the `weaken` capability only adds its own match, made owner-class too).
    let mut findings = findings;
    for m in &mut matches {
        let weakens = (rules.rules.iter())
            .any(|r| r.id == m.rule && r.capability.as_deref() == Some(weaken::CAPABILITY));
        if weakens || m.rule == weaken::RULE {
            m.approval = Approval::Owner;
        }
        // A repo rule with the capability under another id also counts as R-weaken, so no
        // signature that keys on the id can pass it.
        if weakens && m.rule != weaken::RULE && findings.is_empty() {
            findings.extend(m.evidence.iter().map(|e| format!("{}: {e}", m.rule)));
        }
    }
    if !findings.is_empty() {
        matches.retain(|m| m.rule != weaken::RULE);
        matches.push(risk::Match {
            rule: weaken::RULE.into(),
            why: weaken::WHY.into(),
            approval: Approval::Owner,
            evidence: findings.clone(),
        });
    }
    // A renamed file with no patch and no changed lines is a pure rename or a renamed binary
    // that changed: only the same blob under both names is the pure rename. One tree read, and
    // only when such a file exists; an unreadable or cut tree proves nothing.
    let mut base_tree = None;
    let views: Vec<FileView> = pr_files
        .iter()
        .map(|f| {
            let candidate =
                f.status == "renamed" && f.patch.is_none() && f.additions + f.deletions == 0;
            let same_blob = candidate && {
                let tree = base_tree.get_or_insert_with(|| {
                    gh.tree(&pull.base_sha)
                        .ok()
                        .flatten()
                        .filter(|t| !t.truncated)
                });
                let blob = |p: &str| {
                    tree.as_ref()?
                        .entries
                        .iter()
                        .find(|e| e.path == p && e.kind == "blob")
                        .map(|e| e.sha.clone())
                };
                let old = f.previous_filename.as_deref().and_then(blob);
                old.is_some() && old == f.sha
            };
            FileView {
                path: f.filename.clone(),
                status: f.status.clone(),
                has_patch: f.patch.is_some(),
                changes: f.additions + f.deletions,
                same_blob,
            }
        })
        .collect();
    matches.extend(unseen_diff(&views, pull.changed_files));
    if let Some((_, evidence)) = revert_findings(gh, &rules, &pull, &pr_files)
        && !evidence.is_empty()
    {
        matches.push(risk::Match {
            rule: "R-revert".into(),
            why: "a revert of an owner-class PR, or not its exact inverse, needs the owner".into(),
            approval: Approval::Owner,
            evidence,
        });
    }
    // Key and owner changes need the owner's own GitHub approval, never a signature.
    let trust = trust_files_changed_in(
        files
            .iter()
            .map(|f| (f.path.as_str(), f.previous_path.as_deref())),
        &roots,
    );
    // D-022: under the quorum policy (read at base) its trust root is the owner's too.
    let (quorum_root, root_cause) = quorum_trust_root(gh, &pr_files, &roots, (base, head))?;
    // D-027: owner delegation (read at base) lets the quorum signature cover the trust root.
    let delegated = delegation_at(gh, base)?;
    // Built in, whatever the repo's rules say (bosun#706): a trust-root change is high risk and
    // the owner's, so a PR that rewrites the base rules cannot make itself normal risk.
    let mut root_hits: Vec<String> = trust.iter().chain(&quorum_root).cloned().collect();
    root_hits.sort();
    root_hits.dedup();
    if !root_hits.is_empty() {
        matches.retain(|m| m.rule != TRUST_RULE);
        matches.push(risk::Match {
            rule: TRUST_RULE.into(),
            why: if delegated {
                "the PR changes the trust root (D-022): owner delegation (D-027) lets the quorum approve".into()
            } else {
                "the PR changes the trust root (D-022): only the owner approves".into()
            },
            approval: Approval::Owner,
            evidence: root_hits,
        });
    }
    // The critical floor: a delegate never approves the approval system, secrets or prod.
    let critical = if matches.iter().any(|m| m.approval == Approval::Delegate) {
        risk::critical_in(&matches, &files, &roots)
    } else {
        Vec::new()
    };
    apply_floor(&mut matches, &critical);
    let level = risk::level(&matches);
    let high = level == "high";
    // D-033, read at base: a sensitive PR passes with a notice unless a hard stop (a secret value,
    // an incomplete listing, R-prod-write, a base config that fails) or a halt sends it to the owner.
    let unattended = high && unattended_at(gh, base)?;
    let stops = if unattended {
        risk::unattended_stops(&matches, &quorum_root)
    } else {
        Vec::new()
    };
    let mut halt_note: Option<&str> = None;
    if unattended && stops.is_empty() {
        match halt_reason(gh) {
            Ok(None) => {}
            Ok(Some((why, _))) => {
                eprintln!("bosun: risk-check: bosun is halted ({why}): the owner approves");
                halt_note = Some("bosun is halted");
            }
            Err(e) => {
                eprintln!(
                    "bosun: risk-check: cannot tell whether bosun is halted ({}): the owner approves",
                    e.message
                );
                halt_note = Some("cannot tell whether bosun is halted");
            }
        }
    }
    let notice = unattended && stops.is_empty() && halt_note.is_none();
    let out_of_touch = out_of_touch(gh, ctx, &tasks, &pr_files, pull.changed_files);

    let warning = out_of_touch.as_deref().and_then(touch_warning);
    if let Some(w) = &warning {
        eprintln!("bosun: risk-check: {w}");
    }
    // A warning only: the status description, the level and the state stay as they are. The
    // PR body carries it where it already carries a Risk note (high risk).
    let note = (high && notice).then(|| {
        let extra: Vec<String> = warning.iter().map(|w| format!("warning: {w}")).collect();
        risk::sensitive_note(&matches, &extra)
    });
    let note = note.or_else(|| {
        high.then(|| {
            let note = risk_note(&matches, head);
            match &warning {
                Some(w) => note.replacen(
                    "## Risk: high\n\n",
                    &format!("## Risk: high\n\n- **warning:** {w}\n"),
                    1,
                ),
                None => note,
            }
        })
    });
    let body = replace_note(&pull.body, note.as_deref());
    if body != pull.body && !w.is_dry() {
        gh.update_pull_body(n, &body)?;
    }

    let view = if high {
        owner_view(gh, base)?
    } else {
        OwnerView::default()
    };
    let owners = view.logins();
    if !trust.is_empty() && !delegated {
        eprintln!(
            "bosun: risk-check: the PR changes {}: signed approvals do not count",
            trust.join(", ")
        );
    }
    // An unseen diff may hide a trust file: no signature counts then either.
    let unseen = matches.iter().any(|m| m.rule == "R-unseen");
    if unseen {
        eprintln!(
            "bosun: risk-check: bosun could not see the whole diff: signed approvals do not count"
        );
    }
    // D-022: on the quorum trust root the owner's own review or `/bosun approve <sha>` comment
    // is the only approval; a key's signature (owner role included) never stands for the owner.
    if !quorum_root.is_empty() {
        eprintln!(
            "bosun: risk-check: the PR changes the quorum trust root ({}): signed approvals do not count",
            quorum_root.join(", ")
        );
        if let Some(cause) = &root_cause {
            eprintln!("bosun: risk-check: {cause}");
        }
    }
    let signed_ok = (trust.is_empty() || delegated) && quorum_root.is_empty() && !unseen;
    // D-027: delegation covers the trust root only with the quorum (autonomous/bootstrap, signer)
    // form and its two-verdict floor; a plain owner-role v1/v2 signature never covers it.
    let plain_ok = !delegated
        || (trust.is_empty() && delegated_root(gh, &pr_files, &roots, (base, head)).is_empty());
    if !plain_ok {
        eprintln!(
            "bosun: risk-check: owner delegation (D-027) covers the trust root only with the quorum signature: a plain signature does not count"
        );
    }
    let requirement = requirement(&matches);
    let (mut bootstrap, policy_source) = if high && signed_ok && !notice {
        let excluded = bootstrap_excluded(&pr_files, &matches, &roots);
        let today = ctx.now.to_string();
        let pr = (&pr_files[..], &matches[..], requirement);
        let ctx = (&excluded[..], &capabilities[..], &quorum_root[..]);
        orchestrator_window(gh, base, &today[..10], pr, ctx)?
    } else {
        (Err("signed approvals do not count on this PR".into()), None)
    };
    let quorum = policy_source.is_some_and(|(p, _)| p == Policy::Quorum);
    let policy_source = policy_source.map(|(_, s)| s);
    let repo = ctx.repo.to_string();
    let linked = linked_issues_in(&pull.body, &repo);
    // D-017: the signature counts only with a clean verdict and a task the author leased.
    let auto = if policy_source.is_some() && bootstrap.is_ok() && !notice {
        autonomous_inputs(gh, &pull, &repo)?
    } else {
        None
    };
    if policy_source.is_some() && bootstrap.is_ok() && auto.is_none() {
        let rule = if quorum {
            "quorum (D-022)"
        } else {
            "autonomous mode (D-017)"
        };
        bootstrap = Err(format!(
            "{rule} needs an open linked task leased by the author"
        ));
    }
    let autonomous = auto.is_some();
    // D-022: a halted bosun (or one that cannot tell) counts no signature.
    if quorum && bootstrap.is_ok() {
        match halt_reason(gh) {
            Ok(None) => {}
            Ok(Some((why, _))) => {
                eprintln!(
                    "bosun: risk-check: bosun is halted ({why}): the quorum signature does not count"
                );
                halt_note = Some("bosun is halted");
                bootstrap = Err(format!("bosun is halted: {why}"));
            }
            Err(e) => {
                eprintln!(
                    "bosun: risk-check: cannot tell whether bosun is halted ({}): the quorum signature does not count",
                    e.message
                );
                halt_note = Some("cannot tell whether bosun is halted");
                bootstrap = Err(format!(
                    "cannot tell whether bosun is halted: {}",
                    e.message
                ));
            }
        }
    }
    // D-022: while halted (or unknown) no signature counts, a key of any role included.
    let signed_ok = signed_ok && halt_note.is_none();
    let unlinked =
        linked.is_empty() && matches!(requirement, Approval::TwoVerdicts | Approval::Delegate);
    let models = review_models(gh, base)?;
    let flow = flow_at(gh, base)?;
    let need = Need {
        repo: &ctx.repo,
        pr: n,
        by_bot: pull.by_bot(),
        base_ref: &pull.base_ref,
        view: &view,
        signed_ok,
        bootstrap: bootstrap.as_deref().ok(),
        requirement,
        linked: &linked,
        unlinked,
        autonomous: auto.as_ref(),
        quorum,
        flow,
        models: models.as_deref(),
        signer_on: signer_on(gh, base)?,
        plain_ok,
    };
    let found = if high && !notice {
        approval_on(gh, &need, head)?
    } else {
        Found::default()
    };
    if let Some(why) = &found.delegate_blocked {
        eprintln!("bosun: risk-check: a delegate cannot approve: {why}");
    }
    let passed_on_head = !high || notice || found.passed();
    // An older head's approval carries over a clean merge of main (design §3 C7), judged by `need`.
    let carried = if passed_on_head {
        None
    } else {
        default_branch(gh).ok().and_then(|branch| {
            // D-022: a quorum signature names the older head `h`; the clean verdicts are counted
            // again on this head (`found`), so a carry never rests on the verdicts of `h` alone.
            let approve = |h: &str| {
                let f = approval_on(gh, &need, h).ok()?;
                // Any key (owner role included) is a signature: it needs the recount.
                let by_signature = need.quorum && matches!(f.kind, Some(Approver::Key { .. }));
                let recounted = found.autonomous_verdicts.len() >= flow.verdicts_needed;
                (!by_signature || recounted).then_some(f)
            };
            carry_approval_in(gh, &pull, &branch, (&owners, Some(&view)), &approve)
        })
    };
    let Found {
        mut approved_by,
        kind,
        mut verdicts,
        mut delegate_verdicts,
        delegate_blocked,
        autonomous_verdicts,
        ..
    } = found;
    let carried_from = carried.as_ref().map(|(h, ..)| h.clone());
    if let Some((_, who, counted)) = carried {
        approved_by = Some(who);
        // The sessions counted on h, shown as the head path shows them.
        match requirement {
            Approval::TwoVerdicts => verdicts = counted,
            Approval::Delegate => delegate_verdicts = counted,
            _ => {}
        }
    }
    let by_verdicts = verdicts.len() >= flow.verdicts_needed;
    let passed = passed_on_head || carried_from.is_some();

    let ids: Vec<&str> = matches.iter().map(|m| m.rule.as_str()).collect();
    let teams_unreadable = !view.unreadable.is_empty();
    let tag = |h: &String| format!(" (carried from {})", &h[..7]); // a full sha (`candidates`)
    let from: String = carried_from.iter().map(tag).collect();
    let description = match (&approved_by, high) {
        (_, false) => "normal risk".to_string(),
        (_, _) if notice => format!(
            "sensitive files touched, no approval needed (unattended, D-033): {}",
            ids.join(", ")
        ),
        (Some(who), _) => format!("high risk ({}), approved by {who}{from}", ids.join(", ")),
        (None, _) if by_verdicts => format!(
            "high risk ({}), approved by {}: {}",
            ids.join(", "),
            flow.verdicts_text(),
            verdicts.join(", ")
        ),
        (None, _) if unattended && halt_note.is_some() => format!(
            "high risk, unattended (D-033): {}: {}",
            halt_note.unwrap_or_default(),
            ids.join(", ")
        ),
        (None, _) if !stops.is_empty() => format!(
            "high risk, owner approval needed (unattended stop: {}): {}",
            stops.join("; "),
            ids.join(", ")
        ),
        (None, _) if halt_note.is_some() => format!(
            "high risk, quorum (D-022): {}, no signature counts: {}",
            halt_note.unwrap_or_default(),
            ids.join(", ")
        ),
        (None, _) if autonomous && quorum => format!(
            "high risk, quorum (D-022): {} clean verdict{} and orchestrator signature needed: {}",
            flow.verdicts_needed,
            plural(flow.verdicts_needed),
            ids.join(", ")
        ),
        (None, _) if autonomous => format!(
            "high risk, autonomous mode (D-017): clean verdict and orchestrator signature needed: {}",
            ids.join(", ")
        ),
        (None, _) if unlinked => format!(
            "high risk, owner approval needed (links no task, so verdicts cannot count): {}",
            ids.join(", ")
        ),
        (None, _) if !critical.is_empty() => format!(
            "high risk, owner approval needed (critical: {}): {}",
            critical.join(", "),
            ids.join(", ")
        ),
        (None, _) if requirement == Approval::Delegate => format!(
            "high risk, owner approval needed (or a delegate): {}",
            ids.join(", ")
        ),
        (None, _) if requirement == Approval::TwoVerdicts => format!(
            "high risk, {} needed ({}/{}): {}",
            flow.verdicts_text(),
            verdicts.len(),
            flow.verdicts_needed,
            ids.join(", ")
        ),
        (None, _) => format!("high risk, owner approval needed: {}", ids.join(", ")),
    };
    let description = format!("{description}{}", view.status_suffix());
    let state = if passed { "success" } else { "failure" };
    let rules: Vec<String> = matches
        .iter()
        .map(|m| {
            let mut line = format!("- {}", m.rule);
            let why = crate::core::text::inert(&m.why, 200);
            if !why.is_empty() {
                line.push_str(&format!(": {why}"));
            }
            for e in m.evidence.iter().take(5) {
                let e = crate::core::text::inert(e.strip_prefix("path ").unwrap_or(e), 200);
                if !e.is_empty() {
                    line.push_str(&format!("\n  - {e}"));
                }
            }
            if m.evidence.len() > 5 {
                line.push_str(&format!("\n  - +{} more", m.evidence.len() - 5));
            }
            line
        })
        .collect();
    let mut label_data: Option<&str> = None;
    let mut label_line = String::new();
    let has_label = pull.labels.iter().any(|l| l == risk::SENSITIVE_LABEL);
    if notice && !w.is_dry() {
        if has_label {
            label_data = Some("set");
        } else {
            // The workflow token may not create a missing label: ignore that error and try to add.
            let _ = gh.ensure_label(
                risk::SENSITIVE_LABEL,
                "fbca04",
                "sensitive files changed without approval (D-033)",
            );
            match gh.add_labels(n, &[risk::SENSITIVE_LABEL]) {
                Ok(()) => label_data = Some("set"),
                Err(e) => {
                    label_data = Some("not-set");
                    label_line = format!(
                        "label bosun:sensitive not set ({}): the owner runs gh label create bosun:sensitive once",
                        crate::core::text::inert(&e.message, 200)
                    );
                }
            }
        }
    } else if !notice && has_label && !w.is_dry() {
        let _ = gh.remove_label(n, risk::SENSITIVE_LABEL);
    }
    let summary = if notice {
        let mut lines: Vec<String> = Vec::new();
        for m in &matches {
            let why = crate::core::text::inert(&m.why, 200);
            lines.push(format!("- {}: {why}", m.rule));
            for e in &m.evidence {
                let e = crate::core::text::inert(e.strip_prefix("path ").unwrap_or(e), 200);
                if !e.is_empty() {
                    lines.push(format!("  - {e}"));
                }
            }
        }
        let paths: Vec<_> = (pr_files.iter())
            .map(|f| {
                (
                    &*f.filename,
                    f.previous_filename.as_deref(),
                    f.patch.as_deref(),
                )
            })
            .collect();
        let mut tail = String::new();
        if crate::gates::ci_ok::ci_input_changed_patched(paths, &[]).is_some() {
            tail.push_str("\nThis PR changes what its own CI runs\n");
        }
        for f in pr_files.iter().filter(|f| f.patch.is_none()) {
            tail.push_str(&format!(
                "\ncontent not scanned: {}",
                risk::plain(&f.filename)
            ));
        }
        if !label_line.is_empty() {
            tail.push_str(&format!("\n\n{label_line}"));
        }
        format!(
            "{description}\n\nMatched rules:\n{}\n{tail}",
            lines.join("\n")
        )
    } else {
        format!("{description}\n\nMatched rules:\n{}", rules.join("\n"))
    };
    if notice && !w.is_dry() {
        crate::cli::approve::append_step_summary(&format!(
            "{HEADING_SENSITIVE}\n\nPR #{n}, head `{head}`\n\n{summary}\n\n"
        ));
    }
    w.post_full(head, CONTEXT, state, &description, &summary)?;
    // After the check is posted, and never an error: a doubt or a failed read is no carry.
    let carried = carry_status(gh, w, &pull, &linked);
    // A green head with no review-verdict gets its own verdict comment applied (spec §8).
    let reapplied = (passed && carried.is_none())
        .then(|| app.and_then(|a| reapply_verdict(a, w, &pull)))
        .flatten();
    // An owner's approval of this exact head also clears an escalated verdict (spec §7).
    // A low-risk head reads the owners' approval only when an escalation waits for it.
    let signer = need.signer_on;
    let cleared = clear_escalation(gh, w, head, &|| match &approved_by {
        Some(who) if high && passed_on_head && kind.is_some_and(|k| k.stands_for_owner(quorum)) => {
            Ok(Some(who.clone()))
        }
        _ if high && !notice => Ok(None),
        _ => {
            let view = owner_view(gh, base)?;
            let by = approver(
                gh,
                &ctx.repo,
                (n, pull.by_bot()),
                head,
                &view,
                signed_ok,
                (None, signer, plain_ok),
            )?;
            // Low risk reads no policy above: under quorum (or a base config that does not
            // parse) a key never stands for the owner.
            let quorum = by.is_some() && quorum_policy_at(gh, base)?;
            Ok(by.filter(|b| b.1.stands_for_owner(quorum)).map(|b| b.0))
        }
    });

    let mut data = json!({"pr": n, "head_sha": head, "level": level, "matches": matches,
        "approved_by": approved_by, "out_of_touch": out_of_touch, "owner_delegation": delegated,
        "verdict_carried_from": carried, "approval_carried_from": carried_from,
        "verdict_reapplied": reapplied});
    if cleared.is_some() {
        data["verdict_cleared_by"] = json!(cleared);
    }
    if w.checks_skipped() {
        data["checks_skipped"] = json!(true);
    }
    if unattended {
        data["policy"] = json!("unattended");
        data["notice"] = json!(notice);
        if let Some(l) = label_data {
            data["label"] = json!(l);
        }
        data["stops"] = json!(stops);
    }
    if teams_unreadable {
        data["owner_teams_unreadable"] = json!(view.unreadable);
    }
    if high {
        data["requirement"] = json!(requirement.name());
        if requirement == Approval::TwoVerdicts {
            data["verdicts"] = json!(verdicts);
        }
        if requirement == Approval::Delegate {
            data["delegate_verdicts"] = json!(delegate_verdicts);
            data["delegate_blocked"] = json!(delegate_blocked);
        }
        if !critical.is_empty() {
            data["critical"] = json!(critical);
        }
        if autonomous {
            data["policy"] = json!(if quorum { "quorum" } else { "autonomous" });
            data["policy_source"] = json!(policy_source);
            data["autonomous_verdicts"] = json!(autonomous_verdicts);
            if quorum {
                data["quorum_verdicts"] = json!(autonomous_verdicts);
            }
        }
    }
    if passed {
        return Ok(Outcome::data(data));
    }
    let owner_fix = if owners.is_empty() && !teams_unreadable {
        format!("fill {OWNERS_PATH} on the base branch, then an owner must approve head {head}")
    } else {
        let review = if pull.by_bot() {
            ""
        } else {
            " an owner's GitHub review (then comment `/bosun recheck` (or re-run the risk workflow)),"
        };
        let fix = format!(
            "an owner in {OWNERS_PATH} must approve head {head}: the owner's own PR comment `/bosun approve {head}`,{review} or a signed approval (`bosun approve {n}@{head} --sign-key <pem>`); a chat approval does not count (D-025)"
        );
        if teams_unreadable {
            format!(
                "{fix}; owner team {} is unreadable and counts no member: {OWNER_TEAM_FIX}",
                view.unreadable.join(", ")
            )
        } else {
            fix
        }
    };
    // A bootstrap-mode signature that does not count says why (D-012).
    let boot = match &bootstrap {
        Err(why) if bootstrap_signed(gh, n, head)? => {
            eprintln!("bosun: risk-check: a bootstrap-mode approval does not count: {why}");
            format!("a bootstrap-mode approval (D-012) does not count: {why}; ")
        }
        _ => String::new(),
    };
    let verdict_class =
        autonomous || matches!(requirement, Approval::TwoVerdicts | Approval::Delegate);
    let model_note = match &models {
        Some(m) if verdict_class => format!(
            "; only verdicts by a model in `[approvals] review_models` ({}) count, a verdict with another or no model does not",
            m.join(", ")
        ),
        _ => String::new(),
    };
    let fix = if autonomous && quorum {
        format!(
            "get {} independent clean verdict{} (approve, confidence >= {}, no {} finding) on head {head} from {} different reviewer session{} (`bosun verdict comment --from -`; neither the author nor the signer), then the orchestrator signs `bosun approve {n}@{head} --sign-key <pem> --bootstrap` (or `--via-signer`); or an owner approval: {owner_fix}",
            flow.verdicts_needed,
            plural(flow.verdicts_needed),
            risk::VERDICT_MIN_CONFIDENCE,
            if flow.block_on_blocker {
                "blocker"
            } else {
                "major"
            },
            flow.verdicts_needed,
            plural(flow.verdicts_needed),
        )
    } else if autonomous {
        format!(
            "get one independent clean verdict (approve, confidence >= {}, no major finding) on head {head} from a reviewer session (`bosun verdict comment --from -`; without CI add `--sign-key <reviewer.pem>`), then the orchestrator signs `bosun approve {n}@{head} --sign-key <pem> --bootstrap`; or an owner approval: {owner_fix}",
            risk::VERDICT_MIN_CONFIDENCE
        )
    } else if unlinked {
        format!(
            "the PR links no task (`Closes #N`), so verdicts cannot be checked for independence: link the task, or get an owner approval: {owner_fix}"
        )
    } else if requirement == Approval::Delegate {
        format!(
            "get one independent review verdict (approve, confidence >= {}, no major finding) on head {head} and a delegate's signed approval (`bosun approve {n}@{head} --sign-key <pem> --as delegate`), or an owner approval: {owner_fix}",
            risk::VERDICT_MIN_CONFIDENCE
        )
    } else if requirement == Approval::TwoVerdicts {
        format!(
            "get {} clean review (approve, confidence >= {}) from {} on head {head}, or an owner approval: {owner_fix}",
            flow.verdicts_text(),
            risk::VERDICT_MIN_CONFIDENCE,
            if flow.verdicts_needed == 1 {
                "a reviewer session"
            } else {
                "different sessions"
            }
        )
    } else {
        owner_fix
    };
    // Agents open PRs through the Claude GitHub App as the owner's login: GitHub refuses the
    // owner's review of it, so say what still works.
    let author_is_owner = view.is_owner(&pull.user);
    let author_note = if author_is_owner {
        data["author_is_owner"] = json!(true);
        let signer = if autonomous {
            format!(
                ", the CI signer (`bosun approve {n}@{head} --via-signer`) where D-017 covers the PR"
            )
        } else {
            String::new()
        };
        format!(
            "; the PR author {} is the owner (agents open PRs through the Claude GitHub App as the owner), so GitHub refuses a self-review: the owner approves with a plain `/bosun approve {head}` comment from their own account, a signed approval (`bosun approve {n}@{head} --sign-key <pem>`){signer}, or merges it themselves",
            pull.user
        )
    } else {
        String::new()
    };
    Err(BosunError::needs_human(
        format!(
            "{boot}PR #{n} is high risk ({}) and not approved on head {head}",
            ids.join(", ")
        ),
        format!("{boot}{fix}{model_note}{author_note}"),
    )
    .with_data(data))
}

/// The risk rules at `base` (the built-in defaults when it has none).
pub(crate) fn base_rules(gh: &dyn Github, base: &str) -> Result<Rules> {
    rules_from(&Remote(gh), base)
}

pub(crate) fn rules_from(src: &dyn Files, base: &str) -> Result<Rules> {
    let roots = code_roots(src, base)?;
    rules_rooted(src, base, &roots)
}

/// [`code_roots`] read from GitHub at `base`.
pub(crate) fn code_roots_at(gh: &dyn Github, base: &str) -> Result<Vec<String>> {
    code_roots(&Remote(gh), base)
}

/// Where bosun's own code lives at `base` (spec §8 monorepo): `""` when the root has
/// [`BOSUN_CODE_MARKER`], and each folder (the `[[folders]]` of the base config, plus `bosun`
/// always, so a base without the table still protects it) that has it. Read from the base only:
/// a PR cannot move its own trust root. An unreadable base config adds no folders.
pub(crate) fn code_roots(src: &dyn Files, base: &str) -> Result<Vec<String>> {
    let mut candidates = vec![String::new(), "bosun".to_string()];
    if let Some(t) = src.read(CONFIG_FILE, base)? {
        candidates.extend(Config::folder_paths_lenient(&t));
    }
    // A path that could leave the repo is never read.
    candidates.retain(|c| c.is_empty() || !c.split('/').any(|s| s == ".." || s.is_empty()));
    candidates.sort();
    candidates.dedup();
    let mut roots = Vec::new();
    for c in candidates {
        let marker = if c.is_empty() {
            BOSUN_CODE_MARKER.to_string()
        } else {
            format!("{c}/{BOSUN_CODE_MARKER}")
        };
        if src.read(&marker, base)?.is_some() {
            roots.push(c);
        }
    }
    Ok(roots)
}

/// The risk rules at `base`, also applied under each of `roots` ([`Rules::rooted`]).
pub(crate) fn rules_rooted(src: &dyn Files, base: &str, roots: &[String]) -> Result<Rules> {
    Ok(match src.read(RULES_PATH, base)? {
        Some(text) => Rules::parse(&text).map_err(|e| {
            BosunError::error(
                format!("{RULES_PATH} at base {base}: {e}"),
                "fix the file on the base branch in a PR; a PR cannot change the rules that judge it",
            )
        })?,
        None => Rules::defaults(),
    }
    .rooted(roots))
}

fn patch_files(files: &[PrFile]) -> Vec<risk::PatchFile<'_>> {
    (files.iter())
        .map(|f| risk::PatchFile {
            path: &f.filename,
            previous_path: f.previous_filename.as_deref(),
            status: &f.status,
            patch: f.patch.as_deref(),
            changes: f.additions + f.deletions,
        })
        .collect()
}

/// Built-in R-revert (§8): `None` without a revert marker, else `(N, evidence)`; no evidence =
/// #N needed no owner and this is its exact inverse. A failed read is evidence, never an error.
pub(crate) fn revert_findings(
    gh: &dyn Github,
    rules: &Rules,
    pull: &Pull,
    pr_files: &[PrFile],
) -> Option<(u64, Vec<String>)> {
    let t = risk::revert_targets(&pull.body);
    let n = *t.first()?;
    let ev = if t.len() > 1 || n == pull.number {
        vec!["the marker names several PRs or this PR".into()]
    } else {
        revert_evidence(gh, rules, pull, pr_files, n)
            .unwrap_or_else(|e| vec![format!("cannot judge #{n}: {}", e.message)])
    };
    Some((n, ev))
}

fn revert_evidence(
    gh: &dyn Github,
    rules: &Rules,
    pull: &Pull,
    pr_files: &[PrFile],
    n: u64,
) -> Result<Vec<String>> {
    let Some(old) = gh.get_pull(n)?.filter(|p| p.merged) else {
        return Ok(vec![format!("#{n} does not exist or is not merged")]);
    };
    let old_files = gh.pull_files(n)?;
    let whole =
        pull.changed_files == pr_files.len() as u64 && old.changed_files == old_files.len() as u64;
    if !whole || old.base_ref != pull.base_ref {
        let why = "the file lists are not whole, or the bases differ";
        return Ok(vec![format!("#{n}: {why}")]);
    }
    let mut ev = Vec::new();
    let problems = risk::inverse_problems(&patch_files(&old_files), &patch_files(pr_files));
    if !problems.is_empty() {
        ev.push(format!(
            "not the exact inverse of #{n}: {}",
            problems.join("; ")
        ));
    }
    let changed: Vec<ChangedFile> = (old_files.iter())
        .map(|f| ChangedFile {
            path: f.filename.clone(),
            previous_path: f.previous_filename.clone(),
            added_lines: f.patch.as_deref().map(added_lines).unwrap_or_default(),
        })
        .collect();
    // #N's labels and links are editable after the merge: its own trusted risk-check outcome
    // counts instead, and only `normal risk` is no owner class (fail closed).
    let trusted = |s: &&crate::github::Status| {
        s.context == CONTEXT && s.creator == crate::core::approve::TRUSTED_CREATOR
    };
    let statuses = crate::github::gate::gate_statuses(gh, &old.head_sha)?; // newest first
    if statuses
        .iter()
        .find(trusted)
        .map(|s| s.description.as_str())
        != Some("normal risk")
    {
        ev.push(format!(
            "#{n} needed the owner (its risk-check was not normal risk)"
        ));
    }
    // The files under today's rules too; a changed manifest counts as a new dependency.
    let deps: Vec<String> = (old_files.iter())
        .filter(|f| is_manifest(&f.filename))
        .map(|f| f.filename.clone())
        .collect();
    let mut ms = evaluate(rules, &changed, &deps, &[]);
    if !weaken_findings(gh, &old_files, &old.base_sha, &old.head_sha)?.is_empty() {
        ms.push(risk::Match {
            rule: weaken::RULE.into(),
            why: weaken::WHY.into(),
            approval: Approval::Owner,
            evidence: Vec::new(),
        });
    }
    let roots = code_roots(&Remote(gh), &pull.base_sha)?;
    let critical = risk::critical_in(&ms, &changed, &roots);
    apply_floor(&mut ms, &critical);
    let owner = |m: &&risk::Match| {
        m.approval == Approval::Owner || ["R-weaken", "R-gate", "R-gov"].contains(&m.rule.as_str())
    };
    let mut ids: Vec<&str> = ms.iter().filter(owner).map(|m| m.rule.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    ev.extend(ids.iter().map(|id| format!("#{n} needed the owner ({id})")));
    Ok(ev)
}

/// What an approval is judged by: the checked head's own diff, the rules and owners at base.
struct Need<'a> {
    repo: &'a RepoId,
    pr: u64,
    /// A Bot opened the PR: no review counts as an owner's approval (see [`approver`]).
    by_bot: bool,
    base_ref: &'a str,
    view: &'a OwnerView,
    signed_ok: bool,
    /// The label under which an orchestrator signature counts as the owner (D-012, D-014): see
    /// `orchestrator_window`.
    bootstrap: Option<&'a str>,
    requirement: Approval,
    linked: &'a [u64],
    unlinked: bool,
    /// Autonomous policy (D-017), nothing excluded: the PR comments and the lease sessions the
    /// signature's clean verdict is judged by.
    autonomous: Option<&'a (Vec<Comment>, Vec<String>)>,
    /// Quorum policy (D-022): the signature also needs [`risk::QUORUM_VERDICTS`] counting verdicts.
    quorum: bool,
    /// `[review]` at base (D-028): verdicts needed and what blocks a verdict.
    flow: risk::Flow,
    /// `[approvals] review_models` at base: when set, only verdicts by these models count.
    models: Option<&'a [String]>,
    /// `[approvals] signer` at base: a signer key's signature counts only while it is true.
    signer_on: bool,
    /// False when owner delegation (D-027) is on and the PR touches the trust root: a plain
    /// owner-role v1/v2 signature does not count, only the quorum form.
    plain_ok: bool,
}

/// Who approved a head (D-022). Only the owner's own GitHub review or `/bosun approve <sha>`
/// comment is the owner; a key signature of any role is a key, never the owner under quorum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Approver {
    /// The owner's own GitHub review or unedited `/bosun approve <sha>` comment.
    Owner,
    /// A key signature. `owner_form`: an owner-role v1/v2 approval, which stands for the owner
    /// only outside quorum; bootstrap, autonomous and delegate signatures never do.
    Key { role: Role, owner_form: bool },
}

impl Approver {
    const OWNER_KEY: Approver = Approver::Key {
        role: Role::Owner,
        owner_form: true,
    };

    /// Whether this approval stands for the owner (it clears an escalated verdict): the owner's
    /// own one always; an owner-role v1/v2 key only when the policy is not quorum.
    pub(crate) fn stands_for_owner(self, quorum: bool) -> bool {
        match self {
            Approver::Owner => true,
            Approver::Key { role, owner_form } => !quorum && owner_form && role == Role::Owner,
        }
    }
}

/// How a head is approved: by an owner or delegate (`approved_by`), or by two verdicts.
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) approved_by: Option<String>,
    /// What `approved_by` is: the owner's own approval or a key signature.
    pub(crate) kind: Option<Approver>,
    pub(crate) verdicts: Vec<String>,
    delegate_verdicts: Vec<String>,
    delegate_blocked: Option<String>,
    autonomous_verdicts: Vec<String>,
    /// `[review] verdicts_needed` at base (D-028) when this was counted.
    needed: usize,
}

impl Found {
    pub(crate) fn passed(&self) -> bool {
        self.approved_by.is_some() || self.verdicts.len() >= self.needed.max(1)
    }

    /// The sessions whose verdicts count in this approval; `None` when an owner approved.
    pub(crate) fn counted(&self) -> Option<&[String]> {
        let delegate = (!self.delegate_verdicts.is_empty()).then_some(&self.delegate_verdicts[..]);
        if self.approved_by.is_none() {
            Some(&self.verdicts)
        } else {
            delegate
        }
    }
}

/// The approval of a high-risk PR on `sha`: an owner, two verdicts, or a delegate.
fn approval_on(gh: &dyn Github, need: &Need, sha: &str) -> Result<Found> {
    let Need { repo, pr, view, .. } = *need;
    let mut found = Found {
        needed: need.flow.verdicts_needed,
        ..Found::default()
    };
    let mut bootstrap = need.bootstrap;
    let mut signed_ok = need.signed_ok;
    if let Some((comments, excluded)) = need.autonomous {
        found.autonomous_verdicts = if need.quorum {
            quorum_clean(comments, sha, excluded, need.models, need.flow)
        } else {
            autonomous_clean(comments, sha, excluded, need.models, need.flow)
        };
        let min = if need.quorum {
            need.flow.verdicts_needed
        } else {
            1
        };
        if found.autonomous_verdicts.len() < min {
            bootstrap = None;
        }
    }
    // D-022: under quorum an owner-role key signature (v1, v2) counts only together with the
    // quorum of clean verdicts, never alone (also when no autonomous verdict can count at all).
    if need.quorum && found.autonomous_verdicts.len() < need.flow.verdicts_needed {
        signed_ok = false;
    }
    // Under the autonomous policy only its own form counts, else only the bootstrap form.
    let form = if need.autonomous.is_some() {
        Form::Autonomous
    } else {
        Form::Bootstrap
    };
    let bootstrap = bootstrap.map(|l| (l, form));
    let by = approver(
        gh,
        repo,
        (pr, need.by_bot),
        sha,
        view,
        signed_ok,
        (bootstrap, need.signer_on, need.plain_ok),
    )?;
    found.kind = by.as_ref().map(|b| b.1);
    found.approved_by = by.map(|b| b.0);
    let open = found.approved_by.is_none() && !need.unlinked;
    // Two verdicts only matter when the owner has not approved and the class allows them.
    if open && need.requirement == Approval::TwoVerdicts {
        let (comments, excluded) = verdict_inputs(gh, pr, need.linked)?;
        found.verdicts = two_verdicts(
            comments.iter().map(|c| (c.user.as_str(), c.body.as_str())),
            sha,
            &excluded,
            need.models,
        );
    }
    // A delegate decides only with one clean independent verdict on the head (spec §8).
    if open && need.requirement == Approval::Delegate {
        found.delegate_blocked = delegation_blocked(gh, need.base_ref, need.linked)?;
        // The quorum-adjusted `signed_ok`: under quorum a delegate key also needs the quorum.
        if found.delegate_blocked.is_none() && signed_ok {
            let (comments, excluded) = verdict_inputs(gh, pr, need.linked)?;
            found.delegate_verdicts = clean_verdicts_in(
                comments.iter().map(|c| (c.user.as_str(), c.body.as_str())),
                sha,
                &excluded,
                need.models,
                need.flow,
            );
            if !found.delegate_verdicts.is_empty() && !owners_withdrawn(gh, pr, sha, view)? {
                let v1 = |f: Form| f == Form::V1;
                let key =
                    signed_approver(gh, repo, pr, sha, &comments, (Role::Delegate, false), &v1)?;
                if key.is_some() {
                    found.kind = Some(Approver::Key {
                        role: Role::Delegate,
                        owner_form: false,
                    });
                }
                found.approved_by = key.map(|id| format!("delegate {id}"));
            }
        }
    }
    Ok(found)
}

/// Turn an escalated, otherwise approving `review-verdict` on `head` green once `owner` (asked
/// only then) names an owner's own approval of that head. A request for changes, a low confidence
/// or a blocker stays red. Never an error.
fn clear_escalation(
    gh: &dyn Github,
    w: &GateWriter,
    head: &str,
    owner: &dyn Fn() -> Result<Option<String>>,
) -> Option<String> {
    let top = crate::github::gate::gate_statuses(gh, head)
        .ok()?
        .into_iter()
        .find(is_verdict)?;
    // Only the approvable form, judged unrounded when the verdict was recorded; an older
    // release's `escalated to the owner; ` form is never cleared (it can hide a request for changes).
    if !top.description.starts_with(APPROVABLE) {
        return None;
    }
    let log = |e: BosunError| {
        eprintln!(
            "bosun: risk-check: cannot clear the escalation: {}",
            e.message
        )
    };
    let who = owner().map_err(log).ok()??;
    let description = format!("owner cleared escalation ({who})");
    w.post(head, VERDICT, "success", &description)
        .map_err(log)
        .ok()?;
    Some(who)
}

/// Carries `review-verdict` of an older head onto exactly `pull.head_sha` (design §3 C7), checking
/// its statuses before and after posting (verdict.yml is not serialized with us). Never an error.
fn carry_status(gh: &dyn Github, w: &GateWriter, pull: &Pull, linked: &[u64]) -> Option<String> {
    let head = pull.head_sha.as_str();
    if w.is_dry() {
        return None;
    }
    // A carried status on top of a real verdict (a run was cancelled mid-post) is repaired first.
    let top = crate::github::gate::gate_statuses(gh, head)
        .ok()
        .and_then(|l| l.into_iter().find(is_verdict));
    if let Some(s) = top.filter(|s| s.description.starts_with(CARRIED)) {
        settle(gh, w, head, &s.description);
        return None;
    }
    let branch = default_branch(gh).ok()?;
    if candidates(gh, pull, &branch).is_empty() {
        return None;
    }
    let view = owner_view(gh, &pull.base_sha).ok()?;
    let h = carry_verdict_in(gh, pull, &branch, linked, (&view.logins(), Some(&view)))?;
    let short: String = h.chars().take(7).collect();
    let text = format!("{CARRIED}{short}: clean merge of the default branch");
    if has_verdict(gh, head) {
        return None;
    }
    w.post(head, VERDICT, "success", &text).ok()?;
    settle(gh, w, head, &text).then_some(h)
}

/// The newest verdict comment for exactly the head (any session), applied when it is an
/// approval, bosun is not halted (and can tell) and the head has no `review-verdict` (a doubt
/// counts as having one, our own withdrawal does not). A red verdict is left to verdict.yml. A
/// neutrally refused comment is ignored, as verdict.yml ignores it (at most `MAX_IGNORED`).
/// After each apply the comments are read again and a newer verdict is applied instead, for at
/// most `REAPPLY_ROUNDS` applies; an unreadable list, a newer verdict that is no approval, or
/// one still racing withdraws. Never an error.
fn reapply_verdict(app: &App, w: &GateWriter, pull: &Pull) -> Option<u64> {
    let gh = app.gh.as_ref();
    let head = pull.head_sha.as_str();
    let blocked = || {
        let top = crate::github::gate::gate_statuses(gh, head)
            .ok()
            .and_then(|l| l.into_iter().find(is_verdict));
        !top.is_some_and(|s| s.description.starts_with(WITHDRAWN)) && has_verdict(gh, head)
    };
    if w.is_dry() || !matches!(halt_reason(gh), Ok(None)) || blocked() {
        return None;
    }
    // Verdict comments for exactly this PR and head newer than `after`, newest first.
    let newer = |after: u64| {
        let mut comments = gh.list_comments(pull.number).ok()?;
        comments.retain(|c| {
            // As `verdict apply` reads it: a Bot's marker-less ```json verdict counts too.
            let text = comment_json(&c.body).or_else(|| {
                (c.user_type == "Bot")
                    .then(|| bot_verdict_json(&c.body))
                    .flatten()
            });
            let v = text.and_then(|t| Verdict::parse(t).ok());
            c.id > after && v.is_some_and(|v| v.head_sha == head && v.pr == pull.number)
        });
        comments.sort_unstable_by_key(|c| std::cmp::Reverse(c.id));
        Some(comments)
    };
    let withdraw = |why: &str| {
        eprintln!("bosun: risk-check: verdict re-apply withdrawn: {why}");
        if let Err(e) = w.post(head, VERDICT, "failure", &format!("{WITHDRAWN}{why}")) {
            eprintln!(
                "bosun: risk-check: cannot withdraw the re-apply: {}",
                e.message
            );
        }
        None
    };
    let (mut cands, mut ignored, mut stands, mut rounds) = (newer(0)?, Vec::new(), None, 0);
    loop {
        // An apply that failed (it may have posted) and was not replaced is withdrawn.
        let done = |stands: Option<u64>| match stands {
            None if rounds > 0 => withdraw("the last re-apply failed"),
            s => s,
        };
        let Some(c) = cands.iter().find(|c| !ignored.contains(&c.id)) else {
            return done(stands);
        };
        let id = c.id;
        if rounds == REAPPLY_ROUNDS {
            return withdraw("newer verdicts kept racing it");
        }
        let applied = match neutral_refusal(gh, c) {
            Ok((Some(_), ..)) => None,
            Ok((None, text, ..)) => {
                let v = text.and_then(|t| Verdict::parse(t).ok());
                if !v.is_some_and(|v| effective(&v).approve && !v.escalate_risk) {
                    if rounds == 0 {
                        return None; // verdict.yml owns red statuses and task moves
                    }
                    return withdraw("a newer verdict that is no approval raced it");
                }
                if rounds == 0 && blocked() {
                    return None;
                }
                Some(apply_verdict(app, id, (false, false)).map(|o| !o.data["status"].is_null()))
            }
            Err(e) => Some(Err(e)),
        };
        match applied {
            // Past a green, an unseen older candidate may be a racing request for changes.
            None | Some(Ok(false)) if ignored.len() == MAX_IGNORED && rounds > 0 => {
                return withdraw("too many refused verdict comments to confirm it");
            }
            None | Some(Ok(false)) if ignored.len() == MAX_IGNORED => return None,
            None | Some(Ok(false)) => {
                ignored.push(id);
                continue;
            }
            Some(Ok(true)) => stands = Some(id),
            Some(Err(e)) => {
                eprintln!("bosun: risk-check: verdict comment {id}: {}", e.message);
                stands = None;
            }
        }
        rounds += 1;
        cands = match newer(id) {
            Some(c) => c,
            None => return withdraw("cannot confirm no newer verdict raced it"),
        };
    }
}

const REAPPLY_ROUNDS: u32 = 3;
const MAX_IGNORED: usize = 20;
const WITHDRAWN: &str = "re-apply withdrawn: ";

const CARRIED: &str = "carried from ";
const UNSURE: &str = "carry withdrawn: could not confirm no verdict raced it";

/// True only when `ours` stands unchallenged on `head`. Another review-verdict is a real verdict
/// that raced us: the newest is posted again. If that fails, or the history is unreadable: withdraw.
fn settle(gh: &dyn Github, w: &GateWriter, head: &str, ours: &str) -> bool {
    let post = |state: &str, text: &str| w.post(head, VERDICT, state, text);
    let seen = crate::github::gate::gate_history(gh, head).map(|l| {
        l.into_iter()
            .find(|s| is_verdict(s) && s.description != ours && !s.description.starts_with(CARRIED))
    });
    match seen {
        Ok(None) => return true,
        Ok(Some(f)) if post(&f.state, &f.description).is_ok() => {}
        _ => _ = post("failure", UNSURE),
    }
    eprintln!("bosun: risk-check: a verdict raced the carry-over; it was not kept");
    false
}

/// "N files outside the task's lease: a, b" (ten names at most, then "and N more"); `None` when
/// there are none.
fn touch_warning(out: &[String]) -> Option<String> {
    if out.is_empty() {
        return None;
    }
    // File names are repo data in a PR body: quoted, and `plain`, so one cannot end the note.
    let quote = |n: &String| format!("`{}`", plain(n));
    let mut names = out
        .iter()
        .take(10)
        .map(quote)
        .collect::<Vec<_>>()
        .join(", ");
    if out.len() > 10 {
        names.push_str(&format!(" and {} more", out.len() - 10));
    }
    let n = out.len();
    Some(format!(
        "{n} file{} outside the task's lease: {names}",
        if n == 1 { "" } else { "s" }
    ))
}

/// The PR files outside the union of its tasks' newest live leases (design C3), for a warning.
/// `None` when the PR links no task, no task has a live lease with a touch, the file list is cut
/// or the comments cannot be read. The tasks are every linked issue with task metadata (a
/// bundle); humans' PRs have no lease and so get `None`.
fn out_of_touch(
    gh: &dyn Github,
    ctx: &Ctx,
    tasks: &[u64],
    pr_files: &[PrFile],
    changed_files: u64,
) -> Option<Vec<String>> {
    // GitHub lists at most 3000 files; a shorter list than it reports is cut.
    if (pr_files.len() as u64) < changed_files || pr_files.len() >= 3000 {
        return None;
    }
    // A bundle: the union of each task's newest live lease (a task without one adds nothing).
    let mut touch: Vec<String> = Vec::new();
    for &task in tasks {
        // Only a warning: a failed read costs the warning, never the check.
        let notes = match trusted_notes(gh, task) {
            Ok(notes) => notes,
            Err(e) => {
                eprintln!(
                    "bosun: risk-check: no touch warning, cannot read the comments of #{task}: {}",
                    e.message
                );
                return None;
            }
        };
        if let Some(lease) = leases_of(task, &notes)
            .into_iter()
            .filter(|l| l.is_live(ctx.now) && !l.touch.is_empty())
            .max_by_key(|l| l.comment_id)
        {
            touch.extend(lease.touch);
        }
    }
    if touch.is_empty() {
        return None;
    }
    let changed: Vec<Changed> = pr_files
        .iter()
        .map(|f| Changed {
            path: f.filename.clone(),
            status: f.status.clone(),
            previous: f.previous_filename.clone(),
            tick_only: plan_tick_file(
                &f.filename,
                &f.status,
                f.previous_filename.as_deref(),
                f.patch.as_deref(),
            ),
        })
        .collect();
    Some(outside(&changed, &touch))
}

/// When a review was submitted; `None` when GitHub gave no time or it does not parse.
pub fn submitted(r: &Review) -> Option<Timestamp> {
    r.submitted_at.as_deref().and_then(parse_rfc3339)
}

/// `owner`'s newest approve, request-changes or dismissed review on `head`, by `submitted_at`
/// (ties by id), not by list position. If any of them has no usable time the order is unknown, so
/// the most withdrawing one is returned (the newest request for changes or dismissal, if any).
fn decisive<'a>(reviews: &'a [Review], owner: &str, head: &str) -> Option<&'a Review> {
    let mine: Vec<&Review> = (reviews.iter())
        .filter(|r| r.user.eq_ignore_ascii_case(owner) && r.commit_id == head)
        .filter(|r| {
            matches!(
                r.state.as_str(),
                "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED"
            )
        })
        .collect();
    if mine.iter().any(|r| submitted(r).is_none()) {
        let against = mine.iter().filter(|r| withdrawn(Some(&r.state)));
        return against
            .max_by_key(|r| r.id)
            .or(mine.iter().max_by_key(|r| r.id))
            .copied();
    }
    mine.into_iter().max_by_key(|r| (submitted(r), r.id))
}

/// The id of `owner`'s decisive review on `head` when it was dismissed.
pub fn dismissed_review(reviews: &[Review], owner: &str, head: &str) -> Option<u64> {
    decisive(reviews, owner, head)
        .filter(|r| r.state == "DISMISSED")
        .map(|r| r.id)
}

/// The state of `owner`'s newest approve, request-changes or dismissed review on `head`.
pub fn decisive_review(reviews: &[Review], owner: &str, head: &str) -> Option<String> {
    decisive(reviews, owner, head).map(|r| r.state.clone())
}

/// The owner who approved `head`: by a GitHub review (their newest decisive review on `head` is
/// an approval) or by an unedited PR comment `/bosun approve <head>`.
/// The approver and its kind: the owner's own approval, or a key signature (D-022).
/// On a PR a Bot opened (`by_bot`) an approving review is ignored, and so lifts no withdrawal:
/// agents act as the owner's login and a review does not say it came through an app.
fn approver(
    gh: &dyn Github,
    repo: &RepoId,
    (pr, by_bot): (u64, bool),
    head: &str,
    view: &OwnerView,
    signed_ok: bool,
    (bootstrap, signer_on, plain_ok): (Option<(&str, Form)>, bool, bool),
) -> Result<Option<(String, Approver)>> {
    let mut reviews = gh.list_reviews(pr)?;
    reviews.retain(|r| !(by_bot && r.state == "APPROVED"));
    let owners = view.logins();
    // While a team is unreadable, a login that may be a member withdraws, never approves.
    let possible = unreadable_withdrawers(view, &reviews);
    let state = |o: &str| decisive_review(&reviews, o, head);
    let by_review = owners
        .iter()
        .find(|o| state(o).as_deref() == Some("APPROVED"));
    if let Some(o) = by_review {
        return Ok(Some((o.clone(), Approver::Owner)));
    }
    let comments = gh.list_comments(pr)?;
    // Only a comment written with a plain user token counts: agent sessions act as the same
    // login through an app, and GitHub marks that in `performed_via_github_app` (spec §8).
    // An edited comment does not count: users with write access can edit others' comments. An
    // owner whose newest decisive review on `head` requests changes, or was dismissed, has
    // withdrawn the approval; after a dismissal only a comment made later than the dismissal
    // (its time on the issue timeline, not the review's) clears it.
    let by_comment = owners.iter().find(|o| match state(o).as_deref() {
        Some("DISMISSED") => {
            let newer = newer_than(&comments, dismissed_at(gh, pr, &reviews, o, head));
            owner_comment(&newer, o, head).is_some()
        }
        s if withdrawn(s) => false,
        _ => owner_comment(&comments, o, head).is_some(),
    });
    if let Some(o) = by_comment {
        return Ok(Some((o.clone(), Approver::Owner)));
    }
    // A signed approval stands for the owner: with no owners it counts for no one, and any
    // owner's request for changes withdraws it. A v1 signature carries no time, so a re-posted
    // old one could pass for new: it never clears a dismissal. Each dismissed owner review needs
    // an owner v2 signature naming its id, and the timeline must show the dismissal.
    let changes = |o: &String| state(o).as_deref() == Some("CHANGES_REQUESTED");
    let possible_withdrawn = possible.iter().any(|o| withdrawn(state(o).as_deref()));
    if !signed_ok || owners.is_empty() || owners.iter().any(changes) || possible_withdrawn {
        return Ok(None);
    }
    let sign = |accept: &dyn Fn(Form) -> bool| {
        signed_approver(
            gh,
            repo,
            pr,
            head,
            &comments,
            (Role::Owner, signer_on),
            accept,
        )
    };
    let ids: Vec<u64> = (owners.iter())
        .filter_map(|o| dismissed_review(&reviews, o, head))
        .collect();
    // A bootstrap-mode signature never clears a dismissal.
    if ids.is_empty() {
        // Bootstrap and autonomous signatures are not owner approvals. D-027: a plain one never
        // covers the trust root under delegation.
        if !plain_ok {
        } else if let Some(id) = sign(&|f| matches!(f, Form::V1 | Form::V2(_)))? {
            return Ok(Some((format!("key {id}"), Approver::OWNER_KEY)));
        }
        let Some((label, form)) = bootstrap else {
            return Ok(None);
        };
        let boot = sign(&|f| f == form)?;
        let kind = Approver::Key {
            role: Role::Owner,
            owner_form: false,
        };
        return Ok(boot.map(|id| (format!("key {id} ({label})"), kind)));
    }
    // D-027: only a plain v2 clears a dismissal, and it never covers the trust root under
    // delegation: the owner acts.
    if !plain_ok {
        return Ok(None);
    }
    let mut by = None;
    for id in ids {
        let seen = (gh.review_dismissed_at(pr, id))
            .map_err(|e| eprintln!("bosun: risk-check: cannot read the timeline: {}", e.message))
            .ok()
            .flatten();
        if id == 0 || seen.and_then(|t| parse_rfc3339(&t)).is_none() {
            return Ok(None);
        }
        let Some(key) = sign(&|f| f == Form::V2(id))? else {
            return Ok(None);
        };
        by.get_or_insert(key);
    }
    Ok(by.map(|id| (format!("key {id}"), Approver::OWNER_KEY)))
}

/// A decisive review in this state withdraws the owner's approvals (anyone with write access can
/// dismiss a review; GitHub then reports DISMISSED).
pub fn withdrawn(state: Option<&str>) -> bool {
    matches!(state, Some("CHANGES_REQUESTED" | "DISMISSED"))
}

/// When `owner`'s decisive review was dismissed (issue timeline); `None` when unknown.
fn dismissed_at(
    gh: &dyn Github,
    pr: u64,
    reviews: &[Review],
    owner: &str,
    head: &str,
) -> Option<Timestamp> {
    let id = decisive(reviews, owner, head)?.id;
    parse_rfc3339(&gh.review_dismissed_at(pr, id).ok()??)
}

/// The comments created after `since`; with no time nothing is newer (fail closed).
fn newer_than(comments: &[Comment], since: Option<Timestamp>) -> Vec<Comment> {
    let Some(since) = since else {
        return Vec::new();
    };
    comments
        .iter()
        .filter(|c| parse_rfc3339(&c.created_at).is_some_and(|t| t > since))
        .cloned()
        .collect()
}

/// Why a delegate cannot approve now, if it cannot: bosun is halted (or cannot tell), the PR
/// targets another branch than the default one, or a linked issue is not an open bosun task
/// with a lease record (a decoy link would hide the real task's capabilities and its lease
/// holders). An unreadable task issue is a reason; an error listing its comments errors the
/// check (fail closed, as every other read here).
pub(crate) fn delegation_blocked(
    gh: &dyn Github,
    base_ref: &str,
    linked: &[u64],
) -> Result<Option<String>> {
    match halt_reason(gh) {
        Ok(None) => {}
        Ok(Some((why, _))) => return Ok(Some(format!("bosun is halted ({why})"))),
        Err(e) => {
            return Ok(Some(format!(
                "cannot tell whether bosun is halted: {}",
                e.message
            )));
        }
    }
    let branch = default_branch(gh)?;
    if base_ref != branch {
        return Ok(Some(format!(
            "the PR targets {base_ref}, not the default branch {branch}"
        )));
    }
    for i in linked {
        let issue = match gh.get_issue(*i) {
            Ok(Some(issue)) => issue,
            Ok(None) => return Ok(Some(format!("linked #{i} does not exist"))),
            Err(e) => return Ok(Some(format!("cannot read linked #{i}: {}", e.message))),
        };
        if issue.pull_request || issue.state != "open" || task_meta(&issue).is_none() {
            return Ok(Some(format!("linked #{i} is not an open bosun task")));
        }
        let notes = gh.list_comments(*i)?;
        if lease_sessions(notes.iter().map(|c| c.body.as_str())).is_empty() {
            return Ok(Some(format!("linked task #{i} has no lease record")));
        }
    }
    Ok(None)
}

/// Whether a signed approval of `head` cannot count: no owners, or an owner's newest decisive
/// review on `head` requests changes or was dismissed.
fn owners_withdrawn(gh: &dyn Github, pr: u64, head: &str, view: &OwnerView) -> Result<bool> {
    let reviews = gh.list_reviews(pr)?;
    let owners = view.logins();
    Ok(owners.is_empty()
        || owners
            .iter()
            .chain(&unreadable_withdrawers(view, &reviews))
            .any(|o| withdrawn(decisive_review(&reviews, o, head).as_deref())))
}

/// The PR's comments oldest first, and the sessions that cannot review it independently: every
/// session with a lease record (past or live) on a linked issue. `bosun pr` records no session
/// for the PR author, so the lease is the only trace of who wrote the change.
pub fn verdict_inputs(gh: &dyn Github, n: u64, ls: &[u64]) -> Result<(Vec<Comment>, Vec<String>)> {
    let mut comments = gh.list_comments(n)?;
    comments.sort_by_key(|c| c.id);
    // In checks mode only the gate App's records count (UC-B2-4).
    for c in &mut comments {
        c.user = crate::github::gate::record_author(&c.user);
    }
    // Only a record of a verdict workflow run counts (issue #39).
    crate::cli::verdict_run::bind_records(gh, &mut comments);
    let mut excluded = Vec::new();
    for i in ls {
        let notes = gh.list_comments(*i)?;
        excluded.extend(lease_sessions(notes.iter().map(|c| c.body.as_str())));
    }
    Ok((comments, excluded))
}

/// [`verdict_inputs`] with every author session the PR shows: the lease holders of the issues its
/// body, title and commits close, and the sessions its commit trailers and the session URLs in its
/// body name. A closed number that holds no issue has no lease, so it is skipped.
pub(crate) fn independent_inputs(
    gh: &dyn Github,
    pull: &Pull,
) -> Result<(Vec<Comment>, Vec<String>)> {
    let repo = format!("{}/{}", gh.repo_owner(), gh.repo_name());
    let messages = gh.pull_commit_messages(pull.number)?;
    let mut linked = linked_issues_in(&pull.body, &repo);
    for text in std::iter::once(&pull.title).chain(&messages) {
        linked.extend(closing_issues_in(text, Some(&repo)));
    }
    linked.sort_unstable();
    linked.dedup();
    linked.retain(|i| !absent(gh, *i));
    let (comments, mut excluded) = verdict_inputs(gh, pull.number, &linked)?;
    excluded.extend(risk::linked_sessions(&pull.body));
    excluded.extend(messages.iter().flat_map(|m| author_sessions(m)));
    Ok((comments, excluded))
}

/// Whether GitHub confirms that `issue` does not exist (404) or was deleted (410). A transferred
/// one (301) may hold a lease, and any other failure says nothing: not absent.
fn absent(gh: &dyn Github, issue: u64) -> bool {
    match gh.get_issue(issue) {
        Ok(found) => found.is_none(),
        Err(e) => e.message.contains(&format!("/issues/{issue}: 410")),
    }
}

/// The review flow of a PR under the unattended policy (D-033), `None` under any other. Read at
/// the PR's base and, for a PR into another branch, on the default branch too (a status belongs
/// to the head, so a weaker branch must not mint a green one for main); the stricter flow wins.
pub(crate) fn unattended_flow(gh: &dyn Github, pull: &Pull) -> Result<Option<risk::Flow>> {
    let mut refs = vec![pull.base_sha.clone()];
    if pull.base_ref != default_branch(gh)? {
        refs.push(default_ref(gh)?);
    }
    let mut out: Option<risk::Flow> = None;
    for r in &refs {
        if unattended_at(gh, r)? {
            let f = flow_at(gh, r)?;
            out = Some(out.map_or(f, |o| risk::Flow {
                verdicts_needed: o.verdicts_needed.max(f.verdicts_needed),
                block_on_blocker: o.block_on_blocker && f.block_on_blocker,
            }));
        }
    }
    Ok(out)
}

/// What the head of `pull` lacks under the unattended `flow`: the bound verdict records on it plus
/// `extra`, `(comment id, record)` not written yet, hold too few clean verdicts of independent
/// sessions. `None`: enough. The sessions that are not independent come with it.
pub(crate) fn unattended_short(
    gh: &dyn Github,
    pull: &Pull,
    flow: risk::Flow,
    extra: &[(u64, Record)],
) -> Result<(Option<String>, Vec<String>)> {
    let (comments, excluded) = independent_inputs(gh, pull)?;
    let models = review_models(gh, &pull.base_sha)?;
    let own: Vec<(u64, String)> = (extra.iter())
        .map(|(id, r)| (*id, format!("Review verdict: x.\n\n{}", r.to_line())))
        .collect();
    let mut all: Vec<(u64, &str, &str)> = (comments.iter())
        .map(|c| (c.id, c.user.as_str(), c.body.as_str()))
        .chain((own.iter()).map(|(id, b)| (*id, risk::VERDICT_AUTHOR, b.as_str())))
        .collect();
    all.sort_by_key(|(id, ..)| *id);
    let all = all.into_iter().map(|(_, user, body)| (user, body));
    let clean = clean_verdicts_in(all, &pull.head_sha, &excluded, models.as_deref(), flow);
    let (clean, need) = (risk::distinct_roots(clean).len(), flow.verdicts_needed);
    let short = (clean < need)
        .then(|| format!("{clean}/{need} independent clean verdicts (unattended, D-033)"));
    Ok((short, excluded))
}

/// Why `review-verdict` may not go green under the unattended policy, where it is the only review
/// gate: the bound verdict records on the head plus `record` (the one being written) hold too few
/// clean verdicts of independent sessions. `None`: enough of them, or another policy. What cannot
/// be read is a reason too (fail closed).
pub(crate) fn unattended_hold(gh: &dyn Github, n: u64, record: &Record) -> Option<String> {
    let Record::Verdict {
        session,
        confidence,
        relayed_by,
        ..
    } = record
    else {
        return None;
    };
    let judge = || -> Result<Option<String>> {
        // Read again: review-ci hands `record` a pull without its body.
        let pull = gh.get_pull(n)?.ok_or_else(|| {
            BosunError::error(format!("PR #{n} does not exist"), "check the PR number")
        })?;
        let Some(flow) = unattended_flow(gh, &pull)? else {
            return Ok(None);
        };
        let own = [(u64::MAX, record.clone())];
        let (Some(short), excluded) = unattended_short(gh, &pull, flow, &own)? else {
            return Ok(None);
        };
        let mine = |s: &str| excluded.iter().any(|e| risk::same_session(e, s));
        let why = if mine(session) || relayed_by.as_deref().is_some_and(mine) {
            "own session of the PR's author; ".to_string()
        } else if let Some(c) = confidence.filter(|c| *c < risk::VERDICT_MIN_CONFIDENCE) {
            format!(
                "confidence {c:.2} is below {:.2}; ",
                risk::VERDICT_MIN_CONFIDENCE
            )
        } else {
            String::new()
        };
        Ok(Some(format!("{why}{short}")))
    };
    judge().unwrap_or_else(|e| Some(format!("cannot check independence: {}", e.message)))
}

/// D-017: the PR's comments and the sessions that cannot review it, only when the PR closes an
/// open task issue (not a PR, not itself, with task meta) with the PR author's lease record, and
/// every other open task it closes is covered too: by the author's lease on it, or (a bundled
/// task) by the author's lease on the PR's lead when no one else has a lease record on it; else no reviewer can be shown independent of the author (a decoy link fails closed).
/// The excluded sessions are every lease session on any linked issue.
pub(crate) fn autonomous_inputs(
    gh: &dyn Github,
    pull: &Pull,
    repo: &str,
) -> Result<Option<(Vec<Comment>, Vec<String>)>> {
    // Without CI a `github-actions[bot]` record is any writer's push workflow (spec section 8).
    if super::pr_no_ci::local_default(gh)? {
        return Ok(None);
    }
    // A bundle: every open task the PR closes is covered. A task is covered by the author's
    // lease on it; a bundled task (stays `ready`, never claimed: spec 04) also by the author's
    // lease on the PR's lead (its `bosun:task-pr` marker), but only while nobody else holds a
    // lease record on it. The lead must be one of those open tasks (it is counted in the loop
    // below only if open) with the author's lease; a closed or unleased lead covers nothing.
    let lead = task_pr_lead(&pull.body);
    let mut lead_leased = false;
    let mut rest: Vec<(u64, Vec<String>)> = Vec::new();
    let mut leased_any = false;
    for i in closing_issues_in(&pull.body, Some(repo)) {
        let open = |x: &Issue| x.state == "open" && !x.pull_request && task_meta(x).is_some();
        if i != pull.number && gh.get_issue(i)?.is_some_and(|x| open(&x)) {
            let notes = gh.list_comments(i)?;
            let by = |c: &&Comment| c.user.eq_ignore_ascii_case(&pull.user);
            let mine = !lease_sessions(notes.iter().filter(by).map(|c| c.body.as_str())).is_empty();
            if mine {
                leased_any = true;
                lead_leased |= lead == Some(i);
                continue;
            }
            let others = lease_sessions(notes.iter().map(|c| c.body.as_str()));
            rest.push((i, others));
        }
    }
    let covered = |(_, others): &(u64, Vec<String>)| lead_leased && others.is_empty();
    let task = leased_any && rest.iter().all(covered);
    let linked = linked_issues_in(&pull.body, repo);
    let (comments, excluded) = verdict_inputs(gh, pull.number, &linked)?;
    Ok(task.then_some((comments, excluded)))
}

/// D-017: the sessions with a counting verdict on `head` ([`risk::autonomous_verdicts`]).
pub(crate) fn autonomous_clean(
    comments: &[Comment],
    head: &str,
    excluded: &[String],
    models: Option<&[String]>,
    flow: risk::Flow,
) -> Vec<String> {
    let c = comments.iter();
    risk::autonomous_verdicts_in(
        c.map(|c| (c.user.as_str(), c.body.as_str(), c.unedited())),
        head,
        excluded,
        models,
        flow,
    )
}

/// D-022: the sessions that make up a quorum on `head` ([`risk::quorum_verdicts`]).
pub(crate) fn quorum_clean(
    comments: &[Comment],
    head: &str,
    excluded: &[String],
    models: Option<&[String]>,
    flow: risk::Flow,
) -> Vec<String> {
    let c = comments.iter();
    risk::quorum_verdicts_in(
        c.map(|c| (c.user.as_str(), c.body.as_str(), c.unedited())),
        head,
        excluded,
        models,
        flow,
    )
}

/// Heading of the unattended notice in the step summary (as in the PR body, D-033).
const HEADING_SENSITIVE: &str = "## Sensitive files (no approval needed)";

/// The built-in rule id of a trust-root change (D-022): owner only, whatever the rules say.
pub const TRUST_RULE: &str = "R-trust";

/// The quorum trust root (D-022) the PR changes, when `[approvals] policy = "quorum"` at base:
/// [`risk::trust_root_changed`] under the code `roots` (workflows and actions in every `[checks]`
/// mode: a workflow the PR adds runs as the verdict author, bosun#706), the pin rule
/// ([`pin_trust_root`]), every CI file of [`risk::workflow_files`], and an added line with a
/// strong secret ([`risk::strong_secret_files`]): a real credential never rides on a quorum.
/// Under the unattended policy (D-033) only the strong secrets are returned: they are a hard stop.
/// Under any other policy a head that turns the unattended policy on (or a head config that does
/// not parse) makes `CONFIG_FILE` trust root when the PR changes it: the guard. Empty otherwise
/// and with no base config. A base config that does not parse fails
/// closed whatever its policy: every changed path is trust root. The list holds paths only; the
/// second value is the cause in that case (for messages, never a path).
pub(crate) fn quorum_trust_root(
    gh: &dyn Github,
    files: &[PrFile],
    roots: &[String],
    (base, head): (&str, &str),
) -> Result<(Vec<String>, Option<String>)> {
    let config = match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => match Config::parse(&t, CONFIG_FILE) {
            Ok(c) => c,
            // Fail closed: a base config that does not parse may be a quorum one, so every
            // changed path is trust root (owner only).
            Err(e) => {
                let all = files.iter().flat_map(|f| {
                    std::iter::once(f.filename.clone()).chain(f.previous_filename.clone())
                });
                let mut all: Vec<String> = all.collect();
                all.sort();
                all.dedup();
                let cause = format!("base config does not parse: {}", e.message);
                return Ok((all, Some(cause)));
            }
        },
        None => return Ok((Vec::new(), None)),
    };
    let paths: Vec<_> = (files.iter())
        .map(|f| (&*f.filename, f.previous_filename.as_deref()))
        .collect();
    let mut guard: Option<(String, String)> = None;
    let policy = config.approvals.policy();
    if policy != Policy::Unattended {
        // D-033 turn-on guard: only the owner's own approval turns the policy on. Judged on the
        // PR's files only (a stale `base.sha` must not trip it); a head config that does not
        // parse counts as turning it on (fail closed).
        let touches = paths
            .iter()
            .any(|(f, prev)| *f == CONFIG_FILE || *prev == Some(CONFIG_FILE));
        if touches {
            let on = match gh.file_at(CONFIG_FILE, head)? {
                Some(t) => Config::parse(&t, CONFIG_FILE)
                    .map_or(true, |c| c.approvals.policy() == Policy::Unattended),
                None => false,
            };
            if on {
                let cause = "the head turns on the unattended policy (D-033): only the owner's own approval counts";
                if policy != Policy::Quorum {
                    return Ok((vec![CONFIG_FILE.to_string()], Some(cause.into())));
                }
                guard = Some((CONFIG_FILE.to_string(), cause.to_string()));
            }
        }
        if policy != Policy::Quorum {
            return Ok((Vec::new(), None));
        }
    }
    let mut out = Vec::new();
    // D-027: owner delegation hands the trust root to the quorum; a strong secret stays out.
    // Unattended (D-033) has no quorum trust root: only the secret stop below.
    if policy == Policy::Quorum && !config.approvals.delegated() {
        out = risk::quorum_trust_paths(&paths, roots);
        out.extend(pin_trust_root(gh, &paths, (base, head)));
    }
    let patches: Vec<_> = (files.iter())
        .map(|f| (&*f.filename, f.patch.as_deref()))
        .collect();
    out.extend(risk::strong_secret_files(&patches));
    let cause = guard.as_ref().map(|(_, c)| c.clone());
    out.extend(guard.map(|(p, _)| p));
    out.sort();
    out.dedup();
    Ok((out, cause))
}

/// Whether owner delegation (D-027) is on at base: `owner_delegation = "all"` under quorum. A
/// config that does not parse or is missing turns it off (fail closed).
pub(crate) fn delegation_at(gh: &dyn Github, base: &str) -> Result<bool> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => Config::parse(&t, CONFIG_FILE).is_ok_and(|c| c.approvals.delegated()),
        None => false,
    })
}

/// Whether `[approvals] policy` at base is quorum; a config that does not parse may be a quorum
/// one, so it reads as quorum (fail closed).
pub(crate) fn quorum_policy_at(gh: &dyn Github, base: &str) -> Result<bool> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => match Config::parse(&t, CONFIG_FILE) {
            Ok(c) => c.approvals.policy() == Policy::Quorum,
            Err(_) => true,
        },
        None => false,
    })
}

/// Whether `[approvals] policy` at base is unattended (D-033); a config that is missing or does
/// not parse reads as not unattended.
pub(crate) fn unattended_at(gh: &dyn Github, base: &str) -> Result<bool> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => {
            Config::parse(&t, CONFIG_FILE).is_ok_and(|c| c.approvals.policy() == Policy::Unattended)
        }
        None => false,
    })
}

/// `[approvals] signer` at base; a config that does not parse turns it off (fail closed).
fn signer_on(gh: &dyn Github, base: &str) -> Result<bool> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => Config::parse(&t, CONFIG_FILE).is_ok_and(|c| c.approvals.signer),
        None => false,
    })
}

/// `[approvals] autonomous_allow` on `base`: `None` when unset; a base config that does not parse
/// allows nothing.
pub(crate) fn autonomous_allow(gh: &dyn Github, base: &str) -> Result<Option<Vec<String>>> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => match Config::parse(&t, CONFIG_FILE) {
            Ok(c) => c.approvals.autonomous_allow,
            Err(_) => Some(Vec::new()),
        },
        None => None,
    })
}

/// `[approvals] oneoff_allow` on `base`, parsed; a missing or bad config or glob allows nothing.
pub(crate) fn oneoff_allow(gh: &dyn Github, base: &str) -> Result<Vec<crate::core::glob::Glob>> {
    let c = gh.file_at(CONFIG_FILE, base)?;
    let c = c.and_then(|t| Config::parse(&t, CONFIG_FILE).ok());
    let globs = c.and_then(|c| c.approvals.oneoff_allow).unwrap_or_default();
    Ok(globs
        .iter()
        .filter_map(|g| crate::core::glob::Glob::parse(g).ok())
        .collect())
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The review flow (`[review] verdicts_needed`, `block_on`, D-028) on `base`. No config, or one
/// that does not parse, gives the strict default: two verdicts, a major blocks.
pub(crate) fn flow_at(gh: &dyn Github, base: &str) -> Result<risk::Flow> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => Config::parse(&t, CONFIG_FILE)
            .map(|c| risk::Flow::from_review(&c.review))
            .unwrap_or_default(),
        None => risk::Flow::default(),
    })
}

/// `[approvals] review_models` on `base` (D-017 and the verdict classes): `None` when unset. A
/// base config that does not parse fails closed (an empty list: no verdict counts).
pub(crate) fn review_models(gh: &dyn Github, base: &str) -> Result<Option<Vec<String>>> {
    Ok(match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => match Config::parse(&t, CONFIG_FILE) {
            Ok(c) => c.approvals.review_models,
            Err(_) => Some(Vec::new()),
        },
        None => None,
    })
}

/// The id of an enrolled key that signed an approval of `head` on this PR (spec §8, signed
/// approvals); `accept` takes the comment's form. Only an owner key signs v2 and bootstrap.
/// The keys come from the default branch only, so a PR cannot enroll its own. Any author and app
/// count: the signature is the proof. A missing or malformed key file, an unknown key or a bad
/// signature is no approval, logged to stderr, never an error.
fn signed_approver(
    gh: &dyn Github,
    repo: &RepoId,
    pr: u64,
    head: &str,
    comments: &[Comment],
    (role, signer_on): (Role, bool),
    accept: &dyn Fn(Form) -> bool,
) -> Result<Option<String>> {
    let sigs: Vec<(u64, Form, &str, &str)> = comments
        .iter()
        .flat_map(|c| {
            signature_lines(&c.body, head)
                .into_iter()
                .map(move |(form, id, sig)| (c.id, form, id, sig))
        })
        .collect();
    if sigs.is_empty() {
        return Ok(None);
    }
    let keys = match enrolled_keys(gh) {
        Ok(keys) => keys,
        Err(why) => {
            eprintln!("bosun: risk-check: signed approvals are off: {why}");
            return Ok(None);
        }
    };
    let (o, r) = (&repo.owner, &repo.name);
    for (comment, form, id, sig) in sigs {
        let msg = match (form, role) {
            (Form::V1, _) => signed_message(role, o, r, pr, head),
            (Form::V2(v), Role::Owner) => signed_message_v2(o, r, pr, head, v),
            (Form::Bootstrap, Role::Owner) => signed_message_bootstrap(o, r, pr, head),
            (Form::Autonomous, Role::Owner) => signed_message_autonomous(o, r, pr, head),
            _ => continue,
        };
        if !accept(form) {
            continue;
        }
        let Some(key) = keys.iter().find(|k| k.id == id) else {
            eprintln!("bosun: risk-check: comment {comment}: unknown key {id:?}, not counted");
            continue;
        };
        // A signer key counts only for the autonomous form, in place of an owner key.
        let role_ok = key.role == role
            || (signer_on
                && role == Role::Owner
                && form == Form::Autonomous
                && key.role == Role::Signer);
        if !role_ok {
            eprintln!(
                "bosun: risk-check: comment {comment}: key {id:?} is a {} key, not counted as {}",
                key.role.name(),
                role.name()
            );
            continue;
        }
        let ok = b64::decode(&key.ed25519)
            .zip(b64::decode(sig))
            .is_some_and(|(k, s)| verify_ed25519(&k, msg.as_bytes(), &s));
        if ok {
            return Ok(Some(key.id.clone()));
        }
        eprintln!(
            "bosun: risk-check: comment {comment}: signature of key {id:?} does not verify for {msg:?}, not counted"
        );
    }
    Ok(None)
}

/// The trust-root entries a changed `.bosun/version` adds under quorum (D-022): one reason from
/// [`risk::pin_change_trust_root`], or none when the pin is untouched or an upgrade to a released
/// version. A pin names releases of bosun's upstream repo (`[approvals] bosun_repo` read at base,
/// default keelstackhq/keelstack), whose `v{version}` ref is looked up there, whatever repo the PR is
/// in. An unparsable base config, an invalid `bosun_repo` and any API error fail closed.
/// The quorum trust root that owner delegation (D-027) hands to the quorum signature (the
/// quorum trust paths and pin changes); a plain signature never covers it.
fn delegated_root(
    gh: &dyn Github,
    files: &[PrFile],
    roots: &[String],
    (base, head): (&str, &str),
) -> Vec<String> {
    let paths: Vec<_> = (files.iter())
        .map(|f| (&*f.filename, f.previous_filename.as_deref()))
        .collect();
    let mut out = risk::quorum_trust_paths(&paths, roots);
    out.extend(pin_trust_root(gh, &paths, (base, head)));
    out
}

pub(crate) fn pin_trust_root(
    gh: &dyn Github,
    paths: &[(&str, Option<&str>)],
    (base, head): (&str, &str),
) -> Vec<String> {
    if !risk::pin_changed(paths) {
        return Vec::new();
    }
    let (old, new) = match (
        gh.file_at(risk::PIN_FILE, base),
        gh.file_at(risk::PIN_FILE, head),
    ) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(e), _) | (_, Err(e)) => {
            return vec![format!(".bosun/version unreadable: {}", e.message)];
        }
    };
    let same = old.as_deref().map(str::trim) == new.as_deref().map(str::trim);
    let released = same
        || match new.as_deref().map(str::trim) {
            Some(v) => match upstream_repo(gh, base) {
                Ok((o, r)) => gh.tag_exists_in(&o, &r, &format!("v{v}")).unwrap_or(false),
                Err(why) => return vec![why],
            },
            None => false,
        };
    (risk::pin_change_trust_root(old.as_deref(), new.as_deref(), released))
        .into_iter()
        .collect()
}

/// The bosun upstream repo from `[approvals] bosun_repo` at `base` (never the head).
fn upstream_repo(gh: &dyn Github, base: &str) -> std::result::Result<(String, String), String> {
    let approvals = match gh.file_at(CONFIG_FILE, base) {
        Ok(Some(t)) => {
            Config::parse(&t, CONFIG_FILE)
                .map_err(|e| format!("{CONFIG_FILE} at base does not parse: {}", e.message))?
                .approvals
        }
        Ok(None) => Default::default(),
        Err(e) => return Err(format!("{CONFIG_FILE} unreadable: {}", e.message)),
    };
    approvals
        .bosun_repo_pair()
        .map_err(|v| format!("[approvals] bosun_repo {v:?} is not owner/name"))
}

/// The signing policy (autonomous or quorum) in force at base and who set it; `None` for the rest.
type SignedPolicy = Option<(Policy, &'static str)>;

/// The label of an orchestrator approval (a bootstrap-form signature) when it can count on this
/// PR, else why not: `[approvals]` at base, read like the rules, decides with the window (D-012),
/// `policy` (D-014) and the PR's rules, exclusions and workflow files.
fn orchestrator_window(
    gh: &dyn Github,
    base: &str,
    today: &str,
    pr: (&[PrFile], &[risk::Match], Approval),
    (excluded, capabilities, trust_root): (&[String], &[String], &[String]),
) -> Result<(std::result::Result<String, String>, SignedPolicy)> {
    let (files, matches, requirement) = pr;
    let approvals = match gh.file_at(CONFIG_FILE, base)? {
        Some(t) => match Config::parse(&t, CONFIG_FILE) {
            Ok(c) => c.approvals,
            Err(e) => return Ok((Err(format!("bootstrap mode is off: {}", e.message)), None)),
        },
        None => Default::default(),
    };
    let paths: Vec<_> = (files.iter())
        .map(|f| (&*f.filename, f.previous_filename.as_deref()))
        .collect();
    let workflows = risk::workflow_files(&paths);
    let rules: Vec<&str> = matches.iter().map(|m| m.rule.as_str()).collect();
    let mut autonomous_excluded =
        risk::autonomous_excluded(&paths, matches, approvals.autonomous_allow.as_deref());
    let patches: Vec<_> = (files.iter())
        .map(|f| (&*f.filename, f.patch.as_deref()))
        .collect();
    autonomous_excluded.extend(risk::path_attributes(&patches));
    let counts = orchestrator_counts(&OrchestratorCase {
        policy: approvals.policy(),
        bootstrap_until: approvals.bootstrap_until.as_deref(),
        today,
        requirement: requirement.name(),
        excluded,
        rules: &rules,
        workflows: &workflows,
        autonomous_excluded: &autonomous_excluded,
        trust_root,
        capabilities,
        delegated: approvals.delegated(),
    });
    let p = approvals.policy();
    let signed = matches!(p, Policy::Autonomous | Policy::Quorum);
    Ok((counts, signed.then(|| (p, approvals.policy_source()))))
}

/// The paths and rules of the PR that a bootstrap-mode approval never covers.
fn bootstrap_excluded(files: &[PrFile], matches: &[risk::Match], roots: &[String]) -> Vec<String> {
    let f: Vec<_> = (files.iter())
        .map(|f| {
            (
                &*f.filename,
                f.previous_filename.as_deref(),
                f.patch.as_deref(),
            )
        })
        .collect();
    risk::bootstrap_excluded_in(&f, matches, roots)
}

/// Whether a comment on the PR has a bootstrap-mode signature line for `head`, valid or not.
fn bootstrap_signed(gh: &dyn Github, pr: u64, head: &str) -> Result<bool> {
    let comments = gh.list_comments(pr)?;
    Ok((comments.iter()).any(|c| {
        (signature_lines(&c.body, head).iter())
            .any(|(f, ..)| matches!(f, Form::Bootstrap | Form::Autonomous))
    }))
}

/// The keys of `.bosun/approvers.toml` on the default branch, read at `refs/heads/<branch>` so
/// a tag or another ref of the same name cannot stand in for it. `Err` says why signed
/// approvals are off: the file is missing, unreadable or malformed (a key that is not 32 bytes
/// of base64 makes the whole file malformed). Never an error of the check.
pub fn enrolled_keys(gh: &dyn Github) -> std::result::Result<Vec<ApproverKey>, String> {
    let git_ref = default_ref(gh).map_err(|e| format!("no default branch: {}", e.message))?;
    let text = match gh.file_at(APPROVERS_PATH, &git_ref) {
        Ok(Some(text)) => text,
        Ok(None) => return Err(format!("{APPROVERS_PATH} is missing on {git_ref}")),
        Err(e) => return Err(format!("cannot read {APPROVERS_PATH}: {}", e.message)),
    };
    let keys = parse_approvers(&text)
        .map_err(|e| format!("{APPROVERS_PATH} on {git_ref} is malformed: {e}"))?;
    let raw: Vec<Option<Vec<u8>>> = keys.iter().map(|k| b64::decode(&k.ed25519)).collect();
    if let Some(k) = keys
        .iter()
        .zip(&raw)
        .enumerate()
        .find(|(i, (_, r))| r.is_some() && raw[..*i].contains(r))
        .map(|(_, (k, _))| k)
    {
        return Err(format!(
            "{APPROVERS_PATH} on {git_ref} is malformed: the public key of {:?} is enrolled twice",
            k.id
        ));
    }
    match keys
        .iter()
        .find(|k| b64::decode(&k.ed25519).is_none_or(|b| b.len() != 32))
    {
        Some(k) => Err(format!(
            "{APPROVERS_PATH} on {git_ref} is malformed: key {:?} is not a base64 32-byte ed25519 key",
            k.id
        )),
        None => Ok(keys),
    }
}

/// The comment that approves `head` for `owner`: unedited, written with a plain user token and
/// exactly `/bosun approve <head>`.
pub fn owner_comment<'a>(comments: &'a [Comment], owner: &str, head: &str) -> Option<&'a Comment> {
    comments.iter().find(|c| {
        c.user.eq_ignore_ascii_case(owner)
            && c.unedited()
            && c.by_user_token()
            && comment_approves(&c.body, head)
    })
}

/// GitHub lists at most this many commits of a PR.
const COMMIT_CAP: usize = 250;

/// Closing refs to this repo's issues in the PR title and commit messages, and why the list may
/// be incomplete: the commit list hit GitHub's 250-commit cap or could not be read (#49: both
/// fail closed to the owner).
fn closing_refs_outside_body(
    gh: &dyn crate::github::Github,
    pull: &crate::github::Pull,
    repo: &str,
) -> crate::app::Result<(Vec<u64>, Option<String>)> {
    let mut out = closing_issues_in(&pull.title, Some(repo));
    // One paged list with the messages (#49): no per-commit read an author could rate-limit.
    let messages = match gh.pull_commit_messages(pull.number) {
        Ok(m) => m,
        Err(e) => {
            return Ok((
                out,
                Some(format!(
                    "cannot read the PR's commit messages ({}): closing refs in them cannot be ruled out",
                    e.message
                )),
            ));
        }
    };
    let cut = (messages.len() >= COMMIT_CAP).then(|| {
        format!(
            "the PR has {COMMIT_CAP} or more commits: closing refs in later commits cannot be ruled out"
        )
    });
    for m in &messages {
        out.extend(closing_issues_in(m, Some(repo)));
    }
    out.sort_unstable();
    out.dedup();
    Ok((out, cut))
}
