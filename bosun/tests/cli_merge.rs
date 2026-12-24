//! `bosun merge <pr>` (plan 2026-11-10 T10, spec D13 as amended by D-019): the orchestrator
//! re-checks the gates for the PR's current head and merges it with `sha = head`.
mod common;

use std::path::Path;
use std::process::Command;

use common::fake::FakeGithub;
use common::{bosun, lease_note, noci, one_object, stamps};
use serde_json::{Value, json};

const NOW: &str = "2026-11-10T10:00:00Z";
const LIVE: &str = "2026-11-10T11:00:00Z";
const BASE: &str = "base0000";
const NO_CI: &str = "[ci]\nprovider = \"none\"\n";
const REG: u64 = 50;
const ORCH: &str = "session_orch";

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success());
}

/// A base commit (the config) and a head commit (`files` on top): `merge` fetches both.
fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    repo_from(&[], &[], files)
}

/// Like `repo`, with `base_files` in the base commit and `removed` deleted by the head commit.
fn repo_from(
    base_files: &[(&str, &str)],
    removed: &[&str],
    files: &[(&str, &str)],
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "claude/t7"]);
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), NO_CI).unwrap();
    for (path, text) in base_files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "base"]);
    for path in removed {
        std::fs::remove_file(dir.path().join(path)).unwrap();
    }
    for (path, text) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "--allow-empty", "-m", "head"]);
    dir
}

fn base_sha(dir: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD~1"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Task 7 in review with PR 20 by `session_w`; `ci` is the base config; `high` adds a
/// workflow change and an owner. `session_orch` is a root session in the registry.
fn setup(high: bool, ci: Option<&str>) -> (FakeGithub, tempfile::TempDir) {
    setup_files(high, ci, &[])
}

fn setup_files(
    high: bool,
    ci: Option<&str>,
    files: &[(&str, &str)],
) -> (FakeGithub, tempfile::TempDir) {
    setup_dir(high, ci, repo(files))
}

fn setup_dir(
    high: bool,
    ci: Option<&str>,
    dir: tempfile::TempDir,
) -> (FakeGithub, tempfile::TempDir) {
    let fake = FakeGithub::start();
    fake.issue(
        7,
        "the task",
        &["bosun:state/review"],
        "Do it.\n<!-- bosun:task {} -->",
    );
    fake.comment(7, &lease_note("session_w", LIVE, "**"));
    fake.pull(20, "t", "claude/t7", "Closes #7");
    fake.pull_as_issue(20, "t");
    if let Some(c) = ci {
        fake.content(".bosun/bosun.toml", BASE, c);
        fake.content(".bosun/bosun.toml", "refs/heads/main", c);
    }
    if high {
        let patch = Some("@@ -0,0 +1,1 @@\n+x");
        fake.pull_file(20, ".github/workflows/ci.yml", "modified", 1, 0, patch);
        fake.content(
            "governance/owners.toml",
            BASE,
            "[[owner]]\ngithub = \"ada\"\n",
        );
    }
    fake.issue(REG, "bosun registry", &["bosun:registry"], "");
    fake.comment(
        REG,
        &format!(
            "{{\"bosun\":\"join\",\"session\":\"{ORCH}\",\"origin\":\"local\",\"depth\":1,\"expires\":\"{LIVE}\"}}"
        ),
    );
    fake.comment(
        REG,
        &format!(
            "{{\"bosun\":\"join\",\"session\":\"session_kid\",\"origin\":\"spawned\",\"depth\":2,\"parent\":\"{ORCH}\",\"expires\":\"{LIVE}\"}}"
        ),
    );
    stamps::ready_all(&fake, dir.path());
    // The PR's base is a real commit of the checkout, as in production.
    let base = base_sha(dir.path());
    fake.pull_set(20, "base", json!({"sha": base, "ref": "main"}));
    // The default branch's gates must really run (a skipped gate fails a merge): a tiny profile.
    tiny_base(&fake);
    if let Some(c) = ci {
        fake.content(".bosun/bosun.toml", &base, c);
    }
    if high {
        fake.content(
            "governance/owners.toml",
            &base,
            "[[owner]]\ngithub = \"ada\"\n",
        );
    }
    (fake, dir)
}

fn verdict(fake: &FakeGithub) {
    verdict_by(fake, "session_rev");
}

fn verdict_by(fake: &FakeGithub, session: &str) {
    noci::signed_verdict(fake, "rev", session);
}

/// The owner's own `/bosun approve <head>` comment (a plain user token, no app footer).
fn owner_approves(fake: &FakeGithub) {
    let head = fake.pull_head(20);
    fake.comment_at(20, "ada", &format!("/bosun approve {head}"), NOW);
}

fn run_as(fake: &FakeGithub, dir: &Path, session: &str, args: &[&str]) -> (i32, Value) {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", session)
        .env("BOSUN_GIT_URL", dir)
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    if v["ok"] == false {
        assert!(!v["error"]["fix"].as_str().unwrap().trim().is_empty());
    }
    (out.status.code().unwrap(), v)
}

fn ready(fake: &FakeGithub, dir: &Path) -> (i32, Value) {
    run_as(fake, dir, "session_w", &["pr", "7", "--ready"])
}

fn merge(fake: &FakeGithub, dir: &Path) -> (i32, Value) {
    run_as(fake, dir, ORCH, &["merge", "20"])
}

fn merge_puts(fake: &FakeGithub) -> Vec<Value> {
    (fake.requests().into_iter())
        .filter(|r| r.method == "PUT" && r.path.ends_with("/pulls/20/merge"))
        .map(|r| serde_json::from_str(r.body.as_deref().unwrap_or("")).unwrap_or(Value::Null))
        .collect()
}

/// No CI, normal risk, clean verdict, ready summary: the orchestrator merges at the head.
#[test]
fn merge_no_ci_ok() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let head = fake.pull_head(20);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["merged"], true, "{v}");
    assert_eq!(v["data"]["head_sha"], head.as_str());
    let puts = merge_puts(&fake);
    assert_eq!(puts.len(), 1, "{puts:?}");
    assert_eq!(puts[0]["sha"], head.as_str());
    assert_eq!(puts[0]["merge_method"], "squash");
    assert!(fake.merged(20));
    assert!(fake.labels_of(7).contains(&"bosun:state/merged".into()));
}

const LOCAL_CI: &str = "[ci]\nenforcement = \"local\"\n";

/// free-private (`[ci] enforcement = "local"`, a CI provider): the local gates, green CI on the
/// exact head, then the merge at the head.
#[test]
fn merge_local_enforcement_ok() {
    let (fake, dir) = setup(false, Some(LOCAL_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let head = fake.pull_head(20);
    fake.check_run(&head, "ci-ok", "completed", Some("success"));
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["merged"], true, "{v}");
    assert_eq!(v["data"]["enforcement"], "local", "{v}");
    let puts = merge_puts(&fake);
    assert_eq!(puts.len(), 1, "{puts:?}");
    assert_eq!(puts[0]["sha"], head.as_str());
}

/// free-private with CI: a red, pending or missing required check on the head blocks the merge.
fn local_ci_blocked(ci_ok: Option<(&str, Option<&str>)>) {
    let (fake, dir) = setup(false, Some(LOCAL_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let head = fake.pull_head(20);
    if let Some((status, conclusion)) = ci_ok {
        fake.check_run(&head, "ci-ok", status, conclusion);
    }
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("ci-ok"),
        "{v}"
    );
    assert!(merge_puts(&fake).is_empty());
    assert!(!fake.merged(20));
}

#[test]
fn merge_local_enforcement_red_ci_blocks() {
    local_ci_blocked(Some(("completed", Some("failure"))));
}

#[test]
fn merge_local_enforcement_pending_ci_blocks() {
    local_ci_blocked(Some(("in_progress", None)));
}

#[test]
fn merge_local_enforcement_missing_ci_blocks() {
    local_ci_blocked(None);
}

/// Green CI on another head does not count for the PR's current head.
#[test]
fn merge_local_enforcement_ci_on_another_head_blocks() {
    let (fake, dir) = setup(false, Some(LOCAL_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.check_run("sha-other", "ci-ok", "completed", Some("success"));
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 1, "{v}");
    assert!(!fake.merged(20));
}

/// Local mode pins no source: a green `ci-ok` posted by another creator (status) or another App
/// (check run) must not pass; the genuine Actions run does.
#[test]
fn merge_local_enforcement_forged_ci_blocks() {
    for forge in ["status", "run"] {
        let (fake, dir) = setup(false, Some(LOCAL_CI));
        verdict(&fake);
        assert_eq!(ready(&fake, dir.path()).0, 0);
        let head = fake.pull_head(20);
        if forge == "status" {
            fake.status_by(&head, "ci-ok", "success", "x", "mallory");
        } else {
            fake.check_run_app(&head, "ci-ok", "completed", Some("success"), "evil", 99);
        }
        let (code, v) = merge(&fake, dir.path());
        assert_eq!(code, 1, "{forge}: {v}");
        assert!(v["error"]["fix"].as_str().unwrap().contains("15368"), "{v}");
        assert!(!fake.merged(20));
    }
}

/// A check hoist.toml pins to another App needs that App's run.
#[test]
fn merge_local_enforcement_pinned_app_required() {
    let hoist =
        "[github]\nrequired_checks = [\"ci-ok\", { context = \"scan\", integration_id = 77 }]\n";
    for (id, ok) in [(15368, false), (77, true)] {
        let (fake, dir) = setup_files(false, Some(LOCAL_CI), &[("hoist.toml", hoist)]);
        fake.content("hoist.toml", BASE, hoist);
        fake.content("hoist.toml", "refs/heads/main", hoist);
        fake.content("hoist.toml", "main", hoist);
        verdict(&fake);
        assert_eq!(ready(&fake, dir.path()).0, 0);
        let head = fake.pull_head(20);
        fake.check_run(&head, "ci-ok", "completed", Some("success"));
        fake.check_run_app(&head, "scan", "completed", Some("success"), "scanner", id);
        let (code, v) = merge(&fake, dir.path());
        assert_eq!(code == 0, ok, "{id}: {v}");
    }
}

/// The head moved after the ready summary: exit 3, nothing merged.
#[test]
fn merge_head_moved_refused() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.pull_head_sha(20, "9999999999999999999999999999999999999999");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 3, "{v}");
    assert!(merge_puts(&fake).is_empty());
    assert!(!fake.merged(20));
}

/// GitHub refuses the PUT because the head moved between the checks and the merge.
#[test]
fn merge_head_moved_at_put_is_conflict() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.fail_path_message("/pulls/20/merge", 409, "Head branch was modified");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 3, "{v}");
    assert!(!fake.merged(20));
}

#[test]
fn merge_child_refused() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    for s in ["session_kid", "session_w", "S/7"] {
        let (code, v) = run_as(&fake, dir.path(), s, &["merge", "20"]);
        assert_eq!(code, 5, "{s}: {v}");
        assert!(
            v["error"]["fix"].as_str().unwrap().contains("handoff-pr"),
            "{v}"
        );
    }
    assert!(merge_puts(&fake).is_empty());
}

/// A root session whose registry record lapsed is told to rejoin, not to hand the PR off.
#[test]
fn merge_root_with_expired_record_is_told_to_join() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.comment(
        REG,
        "{\"bosun\":\"join\",\"session\":\"session_lapsed\",\"origin\":\"local\",\"depth\":1,\"expires\":\"2026-11-10T09:00:00Z\"}",
    );
    let (code, v) = run_as(&fake, dir.path(), "session_lapsed", &["merge", "20"]);
    assert_eq!(code, 5, "{v}");
    let fix = v["error"]["fix"].as_str().unwrap();
    assert!(fix.contains("bosun join"), "{v}");
    assert!(!fix.contains("handoff-pr"), "{v}");
    assert!(merge_puts(&fake).is_empty());
}

/// A spawned session (parent set, depth > 0) keeps the hand-off text, even with a lapsed record.
#[test]
fn merge_spawned_with_expired_record_is_told_to_hand_off() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.comment(
        REG,
        &format!(
            "{{\"bosun\":\"join\",\"session\":\"session_old_kid\",\"origin\":\"spawned\",\"depth\":2,\"parent\":\"{ORCH}\",\"expires\":\"2026-11-10T09:00:00Z\"}}"
        ),
    );
    for s in ["session_old_kid", "session_kid"] {
        let (code, v) = run_as(&fake, dir.path(), s, &["merge", "20"]);
        assert_eq!(code, 5, "{s}: {v}");
        let fix = v["error"]["fix"].as_str().unwrap();
        assert!(fix.contains("handoff-pr"), "{v}");
        assert!(!fix.contains("bosun join"), "{v}");
    }
    assert!(merge_puts(&fake).is_empty());
}

/// The merge runs under a 300 s HTTP budget, not the 120 s default (nor a smaller env value): a
/// 1 s budget would refuse the 1.5 s retry sleep after one 500, a 300 s one waits and merges.
#[test]
fn merge_runs_under_a_300_second_http_budget() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.fail_next(500, 1);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_GIT_URL", dir.path())
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_HTTP_BUDGET_SECS", "1")
        .env("BOSUN_HTTP_MAX_SLEEP_MS", "1500")
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{v}");
    assert!(fake.merged(20));
}

#[test]
fn merge_halted_exit4() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.variable("BOSUN_HALT", "1");
    assert_eq!(merge(&fake, dir.path()).0, 4);
    assert!(merge_puts(&fake).is_empty());
}

/// Gated without the owner's approval: no summary says ready, the merge waits (exit 5).
#[test]
fn merge_gated_without_owner_approval_refused() {
    let (fake, dir) = setup(true, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 5);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
    // With the owner's own approval comment, the merge goes through (re-checked, no rerun needed).
    owner_approves(&fake);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
}

/// No CI and nobody ran `pr --ready`: no summary for the head, exit 5.
#[test]
fn merge_no_ci_without_summary_refused() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
}

#[test]
fn merge_no_ci_main_red_halts() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.issue(9, "main is red", &["bosun:main-red"], "");
    assert_eq!(merge(&fake, dir.path()).0, 4);
    assert!(merge_puts(&fake).is_empty());
}

/// The kill switch is read again right before the merge call: a halt that lands while the gates
/// run (they execute the head's code, for as long as they take) stops the merge, exit 4.
#[test]
fn merge_rechecks_the_kill_switch_after_the_gates() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // The first read (the start of the command) sees no halt; the second sees it.
    fake.after_requests("/actions/variables/BOSUN_HALT", 1, |s| {
        s.variables.insert("BOSUN_HALT".into(), "1".into());
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 4, "{v}");
    assert!(merge_puts(&fake).is_empty(), "merged after the halt");
}

/// Main-open is judged again right before the merge call too: main going red while the gates
/// ran stops the merge, exit 4.
#[test]
fn merge_rechecks_main_open_after_the_gates() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.issue(9, "main is red", &["bosun:main-red"], "");
    fake.hide_from_list(9);
    // Main turns red only at the second kill-switch read, which is the re-check's.
    fake.after_requests("/actions/variables/BOSUN_HALT", 1, |s| {
        s.issues.iter_mut().find(|i| i.number == 9).unwrap().hidden = false;
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 4, "{v}");
    assert!(merge_puts(&fake).is_empty(), "merged while main was red");
}

fn green(fake: &FakeGithub, except: Option<&str>) {
    let head = fake.pull_head(20);
    for c in ["ci-ok", "risk-check", "review-verdict", "main-open"] {
        let state = if Some(c) == except {
            "pending"
        } else {
            "success"
        };
        fake.status(&head, c, state, "x");
    }
}

#[test]
fn merge_github_requires_green_checks() {
    let (fake, dir) = setup(false, None);
    green(&fake, Some("review-verdict"));
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("review-verdict"),
        "{v}"
    );
    assert!(merge_puts(&fake).is_empty());
}

/// The `already_clean` case: every required check green, GitHub cannot turn on auto-merge.
#[test]
fn merge_github_already_clean_ok() {
    let (fake, dir) = setup(false, None);
    green(&fake, None);
    let (code, v) = run_as(
        &fake,
        dir.path(),
        ORCH,
        &["merge", "20", "--method", "rebase"],
    );
    assert_eq!(code, 0, "{v}");
    let puts = merge_puts(&fake);
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0]["merge_method"], "rebase");
    assert!(fake.merged(20));
}

/// Already merged: nothing to do, the task follows.
#[test]
fn merge_already_merged_is_ok() {
    let (fake, dir) = setup(false, None);
    fake.pull_merged(20, "m1");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["merged"], true);
    assert!(merge_puts(&fake).is_empty());
    assert!(fake.labels_of(7).contains(&"bosun:state/merged".into()));
}

/// A stacked PR (base is not the default branch): exit 3, nothing merged, task unchanged.
#[test]
fn merge_stacked_base_refused() {
    let (fake, dir) = setup(false, None);
    green(&fake, None);
    fake.pull_set(20, "base", json!({"sha": BASE, "ref": "claude/other"}));
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 3, "{v}");
    assert!(merge_puts(&fake).is_empty());
    assert!(fake.labels_of(7).contains(&"bosun:state/review".into()));
}

/// The verdict is judged again after the gates ran: one withdrawn meanwhile stops the merge with
/// the re-check's own fix ("a fresh signed verdict"), not the first check's (`bosun review-pack`).
#[test]
fn merge_rechecks_the_verdict_after_the_gates() {
    let (fake, dir) = setup(true, Some(NO_CI));
    verdict(&fake);
    owner_approves(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // The gates read the profile first thing: the verdict is gone by the time they have run.
    fake.after_requests("/contents/.bosun/profiles/rust.toml", 0, |s| {
        s.comments
            .retain(|c| c.body.starts_with("/bosun ready") || c.body.starts_with("/bosun approve"));
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    let fix = v["error"]["fix"].as_str().unwrap();
    assert!(fix.contains("fresh signed verdict"), "{v}");
    assert!(!fix.contains("review-pack"), "{v}");
    assert!(merge_puts(&fake).is_empty(), "merged without a verdict");
}

/// No CI, a ready summary, but the only verdict is the orchestrator's own: exit 5.
#[test]
fn merge_no_ci_verdict_only_from_merger_refused() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict_by(&fake, ORCH);
    // The author's ready accepts it (another session); the merger's own verdict does not count.
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
}

#[test]
fn merge_closed_unmerged_is_conflict() {
    let (fake, dir) = setup(false, None);
    fake.pull_set(20, "state", json!("closed"));
    assert_eq!(merge(&fake, dir.path()).0, 3);
    assert!(merge_puts(&fake).is_empty());
}

/// The token or proxy cannot merge: exit 5, the owner merges in the GitHub app.
#[test]
fn merge_forbidden_is_needs_human() {
    let (fake, dir) = setup(false, None);
    green(&fake, None);
    fake.fail_path("/pulls/20/merge", 403);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["fix"].as_str().unwrap().contains("GitHub app"),
        "{v}"
    );
}

#[test]
fn merge_spawned_origin_refused_even_as_orchestrator() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_ORIGIN", "spawned")
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    assert_eq!(out.status.code().unwrap(), 5);
    assert!(merge_puts(&fake).is_empty());
}

/// Stamp files are never trusted: with none at all the gates still run, on the head, and pass.
#[test]
fn merge_ignores_stamps_and_runs_the_gates() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    std::fs::remove_dir_all(stamps::stamp_dir(dir.path())).unwrap();
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
}

/// A tiny base profile: `fmt` fails when `bad.txt` exists, `lint` always passes.
const TINY: &str = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"sh\", \"-c\", \"test ! -e bad.txt\"]\n[gates.lint]\ncmd = [\"true\"]\n";
/// The head's own profile: every gate passes. It must never be the one that judges.
const LAX: &str = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"true\"]\n";

fn tiny_base(fake: &FakeGithub) {
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", TINY);
}

/// A failing required gate on the exact head: exit 5 naming it, nothing merged.
/// The head's profile says `true` and every stamp is present; the base's definition judges.
#[test]
fn merge_refuses_a_failing_gate_run_on_the_head() {
    let files = [("bad.txt", "x"), (".bosun/profiles/rust.toml", LAX)];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    tiny_base(&fake);
    verdict(&fake);
    // The summary and verdict are fine; only the gates decide.
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["fmt"]), "{v}");
    assert!(merge_puts(&fake).is_empty());
}

/// The same head passes when the gate it fails is not there: the worktree run is real.
#[test]
fn merge_passes_when_the_gates_pass_on_the_head() {
    let (fake, dir) = setup_files(false, Some(NO_CI), &[("ok.txt", "x")]);
    tiny_base(&fake);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    let puts = merge_puts(&fake);
    assert_eq!(puts[0]["sha"], fake.pull_head(20).as_str());
}

/// A workflow that breaks the CI-minute rules (no draft skip, no ready_for_review, no concurrency).
const WASTEFUL: &str = "on:\n  pull_request:\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: true\n";
/// The same workflow, clean.
const FRUGAL: &str = "on:\n  pull_request:\n    types: [opened, synchronize, reopened, ready_for_review]\nconcurrency:\n  group: ci-${{ github.ref }}\n  cancel-in-progress: true\njobs:\n  a:\n    if: github.event.pull_request.draft == false\n    runs-on: ubuntu-latest\n    steps:\n      - run: true\n";

/// No CI: `merge` runs the built-in ci-minutes gate on the head's workflows. A failing one is
/// exit 5 naming it, with every finding in data.findings and the first finding's fix.
#[test]
fn merge_refuses_a_head_whose_workflow_fails_ci_minutes() {
    let files = [(".github/workflows/ci.yml", WASTEFUL)];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["ci-minutes"]), "{v}");
    let findings = v["data"]["findings"].as_array().expect("findings");
    assert!(!findings.is_empty(), "{v}");
    assert_eq!(findings[0]["file"], ".github/workflows/ci.yml", "{v}");
    let first_fix = findings[0]["fix"].as_str().unwrap();
    let fix = v["error"]["fix"].as_str().unwrap();
    assert!(fix.starts_with(first_fix), "{v}");
    assert!(merge_puts(&fake).is_empty());
    assert!(!fake.merged(20));
}

/// The same head with a clean workflow merges: ci-minutes passes on the head.
#[test]
fn merge_passes_a_head_whose_workflow_is_clean() {
    let files = [(".github/workflows/ci.yml", FRUGAL)];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
}

/// What must pass is the default branch's: the head drops `lint` from its own profile, the
/// base keeps it, so the missing lint stamp is exit 5 at `--ready`.
#[test]
fn ready_reads_the_required_gates_from_the_default_branch() {
    let (fake, dir) = setup_files(false, Some(NO_CI), &[(".bosun/profiles/rust.toml", LAX)]);
    tiny_base(&fake);
    verdict(&fake);
    std::fs::remove_file(stamps::stamp_dir(dir.path()).join("lint")).unwrap();
    let (code, v) = ready(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["missing_gates"], json!(["lint"]), "{v}");
}

/// A stamp missing for a gate the default branch does not require is no gap: its profile has no
/// `test` gate, so the missing `test` stamp (and `deps`, which it does not name either) is fine.
#[test]
fn ready_ignores_a_missing_stamp_for_a_gate_the_default_branch_does_not_require() {
    let (fake, dir) = setup(false, Some(NO_CI));
    let lax = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"true\"]\n[gates.lint]\ncmd = [\"true\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", lax);
    verdict(&fake);
    std::fs::remove_file(stamps::stamp_dir(dir.path()).join("test")).unwrap();
    let (code, v) = ready(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    // The same removal of a required gate's stamp is a gap.
    let (fake, dir) = setup(false, Some(NO_CI));
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", lax);
    verdict(&fake);
    std::fs::remove_file(stamps::stamp_dir(dir.path()).join("lint")).unwrap();
    let (code, v) = ready(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["missing_gates"], json!(["lint"]), "{v}");
}

/// Merge refuses an unsigned verdict with a forged session tag, and an App record too.
#[test]
fn merge_counts_only_app_or_signed_verdicts() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // Replace the signed verdict by an unsigned one: only the ready summary remains.
    fake.state
        .lock()
        .unwrap()
        .comments
        .retain(|c| !c.body.contains("bosun-sig"));
    let head = fake.pull_head(20);
    fake.comment_by(
        20,
        "rev",
        &noci::verdict_text(20, &head, "session_rev", "approve"),
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
    noci::app_verdict(&fake, "session_rev");
    assert_eq!(merge(&fake, dir.path()).0, 5);
}

#[test]
fn merge_child_session_env_is_refused_whatever_the_origin() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    for flag in ["1", "true", "yes"] {
        let out = bosun()
            .env("BOSUN_GITHUB_API", fake.url())
            .env("BOSUN_SESSION", ORCH)
            .env("BOSUN_ORIGIN", "local")
            .env("CLAUDE_CODE_CHILD_SESSION", flag)
            .env("BOSUN_NOW", NOW)
            .arg("-C")
            .arg(dir.path())
            .args(["merge", "20"])
            .output()
            .unwrap();
        assert_eq!(out.status.code().unwrap(), 5, "{flag}");
    }
    assert!(merge_puts(&fake).is_empty());
}

/// In a Claude Code cloud session (`CLAUDE_CODE_REMOTE=true`) every session, the top-level one
/// too, has `CLAUDE_CODE_CHILD_SESSION=1`: the flag alone is no child there, and the registry
/// decides (the orchestrator's join, or a spawn record that no child can relabel).
#[test]
fn merge_in_a_cloud_top_level_session_ignores_the_child_flag() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_GIT_URL", dir.path())
        .env("CLAUDE_CODE_CHILD_SESSION", "1")
        .env("CLAUDE_CODE_REMOTE", "true")
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code().unwrap(), 0, "{v}");
    assert!(fake.merged(20));
}

/// In the cloud a session the registry records as spawned (by `bosun spawn`) stays a child.
#[test]
fn merge_in_the_cloud_refuses_a_session_the_registry_records_as_spawned() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", "session_kid")
        .env("CLAUDE_CODE_CHILD_SESSION", "1")
        .env("CLAUDE_CODE_REMOTE", "true")
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    assert_eq!(out.status.code().unwrap(), 5);
    assert!(merge_puts(&fake).is_empty());
}

/// In the cloud a child without any registry record (no spawn record) is no orchestrator: the
/// child flag does not make it one, and nothing is merged. A registered orchestrator still merges
/// (`merge_in_a_cloud_top_level_session_ignores_the_child_flag`).
#[test]
fn merge_in_the_cloud_refuses_a_session_without_a_registry_record() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", "session_unrecorded_child")
        .env("BOSUN_GIT_URL", dir.path())
        .env("CLAUDE_CODE_CHILD_SESSION", "1")
        .env("CLAUDE_CODE_REMOTE", "true")
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code().unwrap(), 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
}

/// The owner's approval is judged again after the gates ran: an approval withdrawn meanwhile
/// stops the merge (exit 5).
#[test]
fn merge_rechecks_the_owner_approval_after_the_gates() {
    let (fake, dir) = setup(true, Some(NO_CI));
    verdict(&fake);
    owner_approves(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // The gates read the profile first thing: the approval is gone by the time they have run.
    fake.after_requests("/contents/.bosun/profiles/rust.toml", 0, |s| {
        s.comments.retain(|c| !c.body.starts_with("/bosun approve"));
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty(), "merged without the approval");
}

/// Main going red while the gates ran (after the first main-open judgment) stops the merge.
#[test]
fn merge_rechecks_main_open_judged_after_the_gates() {
    let (fake, dir) = setup(true, Some(NO_CI));
    verdict(&fake);
    owner_approves(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.issue(9, "main is red", &["bosun:main-red"], "");
    fake.hide_from_list(9);
    fake.after_requests("/contents/.bosun/profiles/rust.toml", 0, |s| {
        s.issues.iter_mut().find(|i| i.number == 9).unwrap().hidden = false;
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 4, "{v}");
    assert!(merge_puts(&fake).is_empty(), "merged while main was red");
}

/// The gate list is the default branch's current one, not the PR base's older copy.
#[test]
fn merge_runs_the_default_branchs_gates_not_the_pr_bases() {
    let (fake, dir) = setup_files(false, Some(NO_CI), &[("bad.txt", "x")]);
    verdict(&fake);
    // `--ready` judges against the default branch (the failing `fmt` is stamped green here).
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // The PR's base sha holds an older, laxer profile; the default branch's TINY still judges.
    fake.content(
        ".bosun/profiles/rust.toml",
        &base_sha(dir.path()),
        "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"true\"]\n[gates.lint]\ncmd = [\"true\"]\n",
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["fmt"]), "{v}");
    assert!(merge_puts(&fake).is_empty());
}

#[test]
fn merge_summary_from_a_non_writer_is_ignored() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let all = fake.comments_of(20);
    let c = all
        .iter()
        .find(|c| c.body.starts_with("/bosun ready "))
        .unwrap();
    fake.permission(&c.user, "read");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(merge_puts(&fake).is_empty());
}

#[test]
fn merge_405_is_conflict_and_a_merge_already_done_is_ok() {
    let (fake, dir) = setup(false, Some(NO_CI));
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    fake.fail_path("/pulls/20/merge", 405);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 3, "{v}");
    assert!(!fake.merged(20));
    // The same 405, but the PR is merged at this head when it is re-read.
    fake.after_requests("/pulls/20", 1, move |s| {
        for p in s.pulls.iter_mut().filter(|p| p["number"] == 20) {
            p["merged"] = json!(true);
            p["state"] = json!("closed");
            p["merge_commit_sha"] = json!("m1");
        }
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

/// The provider is the default branch's, read now: a PR whose own checkout says none, on a repo
/// whose default branch says github, takes the CI path (required checks), not the local one.
#[test]
fn merge_default_branch_github_head_none_takes_the_ci_path() {
    let (fake, dir) = setup(false, Some("[ci]\nprovider = \"github\"\n"));
    verdict(&fake);
    // `repo()` checks out a config that says none: the head's own claim.
    let (code, v) = merge(&fake, dir.path());
    assert_ne!(code, 0, "{v}");
    assert!(merge_puts(&fake).is_empty(), "{v}");
}

/// The head's `rust-toolchain.toml` (and other tool files) never reach the gates: the base has
/// none, so the overlay deletes it before `lint` checks that it is gone.
#[test]
fn merge_deletes_head_tool_files_the_base_lacks() {
    let files = [
        ("rust-toolchain.toml", "[toolchain]\npath = \"/fake\"\n"),
        (".cargo/config.toml", "x = 1\n"),
    ];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    let check = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.lint]\ncmd = [\"sh\", \"-c\", \"test ! -e rust-toolchain.toml && test ! -e .cargo/config.toml\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", check);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    // A base that has the file gets exactly the base's text.
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    let want = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.lint]\ncmd = [\"sh\", \"-c\", \"grep -q real rust-toolchain.toml\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", want);
    fake.content("rust-toolchain.toml", "refs/heads/main", "# real\n");
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

/// The head's nextest config (`retries`, a test filter) is a tool file too: the base's wins.
#[test]
fn merge_deletes_a_head_nextest_config_the_base_lacks() {
    let files = [(".config/nextest.toml", "[profile.default]\nretries = 9\n")];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    let check = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.lint]\ncmd = [\"sh\", \"-c\", \"test ! -e .config/nextest.toml\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", check);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

/// A symlinked `.bosun` in the head would redirect the overlay: exit 5, the target untouched.
#[cfg(unix)]
#[test]
fn merge_refuses_a_symlinked_overlay_target() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "keep").unwrap();
    // The head replaces `.bosun` with a symlink to the outside directory.
    let (fake, dir) = setup(false, Some(NO_CI));
    let d = dir.path();
    git(d, &["rm", "-rq", ".bosun"]);
    std::os::unix::fs::symlink(outside.path(), d.join(".bosun")).unwrap();
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "link"]);
    stamps::ready_all(&fake, d);
    verdict(&fake);
    let head = fake.pull_head(20);
    let summary = bosun::core::approve::ready_summary(&head, &[], "normal", "session_rev", None);
    fake.comment_by(20, "w", &summary);
    let (code, v) = merge(&fake, d);
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("symlink"),
        "{v}"
    );
    let names: Vec<_> = std::fs::read_dir(outside.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["keep.txt"], "{names:?}");
    assert!(merge_puts(&fake).is_empty());
}

/// A head or base that is not a 40-hex commit id is exit 5 before any git call.
#[test]
fn merge_refuses_a_head_that_is_not_40_hex() {
    let (fake, dir) = setup(false, Some(NO_CI));
    fake.pull_head_sha(20, "not-a-sha");
    verdict(&fake);
    let summary =
        bosun::core::approve::ready_summary("not-a-sha", &[], "normal", "session_rev", None);
    fake.comment_by(20, "w", &summary);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("40-hex"),
        "{v}"
    );
    assert!(merge_puts(&fake).is_empty());
}

/// A base whose profiles require nothing but test-integrity cannot vouch for a head: exit 5.
#[test]
fn merge_refuses_a_base_that_requires_no_gates() {
    let (fake, dir) = setup(false, Some(NO_CI));
    let none = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.mutants]\ncmd = [\"true\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", none);
    verdict(&fake);
    // `--ready` itself refuses first; post the summary as a writer would.
    let head = fake.pull_head(20);
    let summary = bosun::core::approve::ready_summary(&head, &[], "normal", "session_rev", None);
    fake.comment_by(20, "w", &summary);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("test-integrity"),
        "{v}"
    );
    assert!(merge_puts(&fake).is_empty());
}

fn profile(fmt: &str, lint: &str) -> String {
    format!(
        "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"sh\", \"-c\", \'\'\'{fmt}\'\'\']\n[gates.lint]\ncmd = [\"sh\", \"-c\", \'\'\'{lint}\'\'\']\n"
    )
}

/// Gates execute the head's code, so they run last: an unapproved high-risk PR never reaches them.
#[test]
fn merge_runs_no_gate_before_the_owner_approves() {
    let _guard = tempfile::tempdir().unwrap();
    let marker = _guard.path().join("ran");
    let (fake, dir) = setup(true, Some(NO_CI));
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile(&format!("touch {}", marker.display()), "true"),
    );
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 5);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(!marker.exists(), "a gate ran before the owner approved");
    owner_approves(&fake);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(marker.exists());
}

/// A gate that rewrites the base's tool config is caught after it ran: exit 5.
#[test]
fn merge_refuses_a_gate_that_rewrites_the_overlay() {
    let (fake, dir) = setup(false, Some(NO_CI));
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile("echo x > clippy.toml", "true"),
    );
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("changed"),
        "{v}"
    );
    assert!(merge_puts(&fake).is_empty());
}

/// Tool files under a stack directory are the base's too.
#[test]
fn merge_overlays_tool_files_under_each_stack_dir() {
    let cfg = format!("{NO_CI}[[stack]]\npath = \"web\"\nprofile = \"rust\"\n");
    let files = [("web/rust-toolchain.toml", "[toolchain]\npath = \"/fake\"\n")];
    let (fake, dir) = setup_files(false, Some(&cfg), &files);
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile("true", "test ! -e rust-toolchain.toml"),
    );
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

fn merge_with(fake: &FakeGithub, dir: &Path, env: &[(&str, &str)]) -> (i32, Value) {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_GIT_URL", dir)
        .env("BOSUN_NOW", NOW)
        .envs(env.iter().copied())
        .arg("-C")
        .arg(dir)
        .args(["merge", "20"])
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

/// Ready for a merge whose base profile has `fmt` run `fmt` (a shell line) and `lint` pass.
fn merge_ready(fmt: &str) -> (FakeGithub, tempfile::TempDir) {
    let (fake, dir) = setup(false, Some(NO_CI));
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile(fmt, "true"),
    );
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    (fake, dir)
}

/// The gates get a clean environment (no inherited variables) and a private HOME, CARGO_HOME
/// and TMPDIR; the repo they run in has its own git dir and none of the checkout's config.
#[test]
fn merge_gates_run_in_a_clean_environment_and_their_own_repo() {
    let fmt = "test -z \"$BOSUN_LEAK\" && test -d .git && test -z \"$(git config --get bosun.marker)\" && for v in $HOME $CARGO_HOME $TMPDIR; do case $v in *bosun-merge*) ;; *) exit 1;; esac; done";
    let (fake, dir) = merge_ready(fmt);
    git(dir.path(), &["config", "bosun.marker", "yes"]);
    let (code, v) = merge_with(&fake, dir.path(), &[("BOSUN_LEAK", "1")]);
    assert_eq!(code, 0, "{v}");
}

/// A gate that skipped vouches for nothing: inside a merge it fails.
#[test]
fn merge_counts_a_skipped_gate_as_failed() {
    let (fake, dir) = setup(false, Some(NO_CI));
    let skip = "[adapters]\npackages = \"cargo-metadata\"\npending = \"rust-ignore\"\nassertions = \"rust\"\n[gates.fmt]\ncmd = [\"true\"]\nrequires = \"nope.txt\"\n[gates.lint]\ncmd = [\"true\"]\n";
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", skip);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["fmt"]), "{v}");
}

/// The overlay is the default branch's, as `--ready` reads it: an older profile at the PR's base
/// sha changes nothing.
#[test]
fn merge_overlays_the_default_branch_not_the_pr_base_sha() {
    let (fake, dir) = merge_ready("true");
    let base = base_sha(dir.path());
    fake.content(
        ".bosun/profiles/rust.toml",
        &base,
        &profile("false", "true"),
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
}

/// The commits come from the fetch URL only, never from the shared checkout's objects: with an
/// empty source the merge stops (exit 5) although the checkout has both commits.
#[test]
fn merge_fetches_into_its_own_repo_and_fails_closed() {
    let (fake, dir) = merge_ready("true");
    let empty = tempfile::tempdir().unwrap();
    git(empty.path(), &["init", "-q"]);
    let src = empty.path().to_str().unwrap();
    let (code, v) = merge_with(&fake, dir.path(), &[("BOSUN_GIT_URL", src)]);
    assert_eq!(code, 5, "{v}");
    assert!(!fake.merged(20));
}

/// A fetch config planted in the shared checkout (an `uploadpack` command) never runs.
#[test]
fn merge_never_runs_the_checkouts_git_config() {
    let (fake, dir) = merge_ready("true");
    let marker = dir.path().join("ran");
    let cmd = format!("touch {}; git-upload-pack", marker.display());
    git(dir.path(), &["config", "remote.origin.uploadpack", &cmd]);
    git(
        dir.path(),
        &["config", "remote.origin.url", dir.path().to_str().unwrap()],
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(!marker.exists());
}

/// A real cargo gate writes `target/`: that build output is not a change, and the merge passes.
#[test]
fn merge_passes_a_real_cargo_gate_that_writes_target() {
    let manifest = "[package]\nname = \"tiny\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
    let lock = "version = 4\n\n[[package]]\nname = \"tiny\"\nversion = \"0.0.0\"\n";
    let files = [
        ("Cargo.toml", manifest),
        ("Cargo.lock", lock),
        ("src/lib.rs", ""),
    ];
    let (fake, dir) = setup_files(false, Some(NO_CI), &files);
    let build = profile("cargo build --locked --offline && test -d target", "true");
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", &build);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge_with(&fake, dir.path(), &[("CARGO_NET_OFFLINE", "true")]);
    assert_eq!(code, 0, "{v}");
}

/// A tracked file under a `target` directory still counts: a gate that edits it exits 5.
#[test]
fn merge_refuses_a_gate_that_edits_a_tracked_file_under_target() {
    let (fake, dir) = setup_files(false, Some(NO_CI), &[("src/target/keep.txt", "a")]);
    let edit = profile("echo b > src/target/keep.txt", "true");
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", &edit);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
}

/// A `.cargo` above the gates' temp repo could hold a runner: refuse (exit 5).
#[test]
fn merge_refuses_a_cargo_dir_above_the_temp_repo() {
    let (fake, dir) = merge_ready("true");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join(".cargo")).unwrap();
    let t = tmp.path().to_str().unwrap();
    let (code, v) = merge_with(&fake, dir.path(), &[("TMPDIR", t)]);
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains(".cargo"),
        "{v}"
    );
}

/// Each gate gets its own HOME, CARGO_HOME and TMPDIR: nothing one gate leaves reaches the next.
#[test]
fn merge_gives_every_gate_fresh_homes() {
    let fmt = "echo \"$HOME $CARGO_HOME $TMPDIR\" > ../.gl";
    let lint = "for v in $HOME $CARGO_HOME $TMPDIR; do ! grep -qF \"$v\" ../.gl || exit 1; done";
    let (fake, dir) = merge_ready(fmt);
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile(fmt, lint),
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

/// Gate directories have fresh random names: a planted `../gate1/cargo/config.toml` is never read.
#[test]
fn merge_gate_dirs_cannot_be_preplanted() {
    let both = "for n in 1 2; do mkdir -p ../gate$n/cargo; echo x > ../gate$n/cargo/config.toml; done; test ! -f \"$CARGO_HOME/config.toml\"";
    let (fmt, lint) = (both, both);
    let (fake, dir) = merge_ready(fmt);
    fake.content(
        ".bosun/profiles/rust.toml",
        "refs/heads/main",
        &profile(fmt, lint),
    );
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

/// Any change to the working tree (a new file, not only the commit) is caught: exit 5.
#[test]
fn merge_refuses_a_gate_that_adds_a_file() {
    let (fake, dir) = merge_ready("echo x > planted.rs");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("changed"),
        "{v}"
    );
}

/// A gate that plants a `.cargo` above the repo (a cargo runner) stops the next gate: exit 5.
#[test]
fn merge_refuses_a_cargo_dir_planted_between_gates() {
    let (fake, dir) = merge_ready("mkdir ../.cargo");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains(".cargo"),
        "{v}"
    );
}

/// A private repo whose fetch URL is not the expected host gets no token: its own error, exit 5,
/// the owner merges.
#[test]
fn merge_names_a_private_repo() {
    let (fake, dir) = merge_ready("true");
    fake.repo_set("visibility", json!("private"));
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    let (m, f) = (
        v["error"]["message"].as_str().unwrap(),
        v["error"]["fix"].as_str().unwrap(),
    );
    assert!(m.contains("private") && f.contains("owner"), "{v}");
}

/// How the fake git host answers.
#[derive(Clone)]
enum Host {
    /// Smart HTTP for this repo, 401 without the token.
    Serve(std::path::PathBuf),
    /// 403 with the request's own credential in the body.
    Echo,
    /// 302 to another host.
    Redirect(String),
}

/// `x-access-token:<token>` as HTTP Basic sends it.
fn basic() -> String {
    bosun::github::b64::encode(format!("x-access-token:{}", common::TOKEN_CANARY).as_bytes())
}

/// A git host on 127.0.0.1: the repo's URL and the `Authorization` header of every request.
fn git_host(host: Host) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/acme/widget.git", server.server_addr());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let header = |n: &'static str| {
                (req.headers().iter().find(|h| h.field.equiv(n)))
                    .map_or(String::new(), |h| h.value.to_string())
            };
            let (auth, protocol) = (header("Authorization"), header("Git-Protocol"));
            log.lock().unwrap().push(auth.clone());
            let reply = |code: u16, kind: &str, body: Vec<u8>| {
                let h = tiny_http::Header::from_bytes("Content-Type", kind).unwrap();
                tiny_http::Response::from_data(body)
                    .with_status_code(code)
                    .with_header(h)
            };
            let resp = match &host {
                Host::Echo => reply(403, "text/plain", format!("no: {auth}").into_bytes()),
                Host::Redirect(to) => {
                    let to = format!("{to}/info/refs?service=git-upload-pack");
                    reply(302, "text/plain", Vec::new())
                        .with_header(tiny_http::Header::from_bytes("Location", to).unwrap())
                }
                Host::Serve(_) if auth != format!("Basic {}", basic()) => {
                    reply(401, "text/plain", Vec::new()).with_header(
                        tiny_http::Header::from_bytes("WWW-Authenticate", "Basic").unwrap(),
                    )
                }
                Host::Serve(repo) => {
                    let refs = req.url().contains("/info/refs");
                    let mut input = tempfile::tempfile().unwrap();
                    std::io::copy(req.as_reader(), &mut input).unwrap();
                    std::io::Seek::rewind(&mut input).unwrap();
                    let mut cmd = Command::new("git");
                    cmd.env("GIT_PROTOCOL", protocol)
                        .args(["upload-pack", "--stateless-rpc"]);
                    if refs {
                        cmd.arg("--http-backend-info-refs");
                    }
                    let out = cmd.arg(repo).stdin(input).output().unwrap().stdout;
                    let (kind, mut body) = match refs {
                        true => (
                            "advertisement",
                            b"001e# service=git-upload-pack\n0000".to_vec(),
                        ),
                        false => ("result", Vec::new()),
                    };
                    body.extend(out);
                    reply(200, &format!("application/x-git-upload-pack-{kind}"), body)
                }
            };
            let _ = req.respond(resp);
        }
    });
    (url, seen)
}

/// `bosun merge` of a private repo fetched from `url`, with a `git` on PATH that logs each call
/// (`cred` when it has the one-shot credential): (exit code, envelope, git log). No output of bosun or of
/// its gates may hold the token.
fn merge_private(fake: &FakeGithub, dir: &Path, url: &str) -> (i32, Value, String) {
    use std::os::unix::fs::PermissionsExt;
    fake.repo_set("visibility", json!("private"));
    let tmp = tempfile::tempdir().unwrap();
    let (bin, log) = (tmp.path().join("bin"), tmp.path().join("git.log"));
    std::fs::create_dir(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    let shim = format!(
        "#!/bin/sh\ncase \"$GIT_CONFIG_VALUE_0\" in *Basic*) c='cred ';; esac\necho \"$c$*\" >> '{}'\nPATH='{path}' exec git \"$@\"\n",
        log.display()
    );
    std::fs::write(bin.join("git"), shim).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_GIT_URL", url)
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_VERBOSE", "1")
        .env("GIT_TRACE_CURL", "1")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .env("PATH", format!("{}:{path}", bin.display()))
        .arg("-C")
        .arg(dir)
        .args(["merge", "20"])
        .output()
        .unwrap();
    let log = std::fs::read_to_string(&log).unwrap_or_default();
    let (o, e) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    for (what, text) in [("stdout", &*o), ("stderr", &*e), ("argv", &log)] {
        no_token(what, text);
    }
    (out.status.code().unwrap(), one_object(&out.stdout), log)
}

fn no_token(what: &str, text: &str) {
    for t in [common::TOKEN_CANARY, &basic()] {
        assert!(!text.contains(t), "the token is in {what}: {text}");
    }
}

/// A private repo is fetched with the token as a one-shot config of that one git call: no other
/// git call, no gate, no file of the temp tree and no argv has it, and `.git/config` is untouched.
#[cfg(unix)]
#[test]
fn merge_private_repo_fetches_with_a_one_shot_credential() {
    let seen = tempfile::tempdir().unwrap();
    let at = seen.path().display();
    // The profile holds this very line, so the search leaves it out.
    let fmt = format!(
        "env > {at}/env; cat .git/config > {at}/config; cat .git/FETCH_HEAD > {at}/fetch; grep -rlF --exclude=rust.toml -e {} -e {} ../ > {at}/files; true",
        common::TOKEN_CANARY,
        basic()
    );
    let (fake, dir) = merge_ready(&fmt);
    let (url, auth) = git_host(Host::Serve(dir.path().to_path_buf()));
    let (code, v, log) = merge_private(&fake, dir.path(), &url);
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
    let auth = auth.lock().unwrap();
    assert!(!auth.is_empty() && auth.iter().all(|a| *a == format!("Basic {}", basic())));
    let cred: Vec<&str> = log.lines().filter(|l| l.starts_with("cred ")).collect();
    assert!(cred.len() == 1 && cred[0].contains(" fetch "), "{log}");
    let read = |n: &str| std::fs::read_to_string(seen.path().join(n)).unwrap();
    let env = read("env");
    assert!(env.contains("CARGO_HOME="), "the gate never ran: {env}");
    no_token("the gate's environment", &env);
    for name in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY", "GIT_CONFIG_VALUE"] {
        assert!(!env.contains(name), "{name}: {env}");
    }
    no_token("FETCH_HEAD", &read("fetch"));
    assert_eq!(read("files"), "", "the token is on disk");
    let fresh = tempfile::tempdir().unwrap();
    git(fresh.path(), &["init", "-q"]);
    let config = std::fs::read_to_string(fresh.path().join(".git/config")).unwrap();
    assert_eq!(read("config"), config);
}

/// With another API host (GHES) the token is not github.com's, so github.com never gets it.
#[cfg(unix)]
#[test]
fn merge_private_repo_never_sends_another_hosts_token_to_github() {
    let (fake, dir) = merge_ready("true");
    let (code, v, log) = merge_private(&fake, dir.path(), "https://github.com/acme/widget.git");
    assert_eq!(code, 5, "{v}");
    assert!(!log.contains("cred "), "{log}");
    assert!(!log.contains(" fetch "), "{log}");
    assert!(!fake.merged(20));
}

/// A refused fetch (the host echoes the credential) stops the merge without showing it: exit 5.
#[cfg(unix)]
#[test]
fn merge_private_repo_failed_fetch_never_shows_the_token() {
    let (fake, dir) = merge_ready("true");
    let (url, auth) = git_host(Host::Echo);
    let (code, v, _) = merge_private(&fake, dir.path(), &url);
    assert_eq!(code, 5, "{v}");
    assert!(auth.lock().unwrap()[0].contains(&basic()));
    assert!(!fake.merged(20));
}

/// A redirect is not followed, so the credential never reaches another host.
#[cfg(unix)]
#[test]
fn merge_private_repo_never_follows_a_redirect() {
    let (fake, dir) = merge_ready("true");
    let (other, other_seen) = git_host(Host::Serve(dir.path().to_path_buf()));
    let (url, first_seen) = git_host(Host::Redirect(other));
    let (code, v, _) = merge_private(&fake, dir.path(), &url);
    assert_eq!(code, 5, "{v}");
    assert!(first_seen.lock().unwrap()[0].contains(&basic()));
    assert!(other_seen.lock().unwrap().is_empty());
    assert!(!fake.merged(20));
}

/// A public repo stays anonymous: the token is not sent although the host asks for it.
#[cfg(unix)]
#[test]
fn merge_public_repo_never_sends_the_token() {
    let (fake, dir) = merge_ready("true");
    let (url, auth) = git_host(Host::Serve(dir.path().to_path_buf()));
    let env = [("BOSUN_GIT_URL", url.as_str()), ("NO_PROXY", "127.0.0.1")];
    let (code, v) = merge_with(&fake, dir.path(), &env);
    assert_eq!(code, 5, "{v}");
    let auth = auth.lock().unwrap();
    assert!(!auth.is_empty() && auth.iter().all(String::is_empty));
}

/// `BOSUN_REQUIRED_CHECKS` can only add checks: naming only `risk-check` does not hide a red
/// `ci-ok`, on the github path or the local one.
#[test]
fn merge_required_checks_env_never_drops_a_default() {
    for (cfg, want) in [(None, 5), (Some(LOCAL_CI), 1)] {
        let (fake, dir) = setup(false, cfg);
        let head = fake.pull_head(20);
        if cfg.is_some() {
            verdict(&fake);
            assert_eq!(ready(&fake, dir.path()).0, 0);
        } else {
            for c in ["risk-check", "review-verdict", "main-open"] {
                fake.status(&head, c, "success", "");
            }
        }
        fake.check_run(&head, "ci-ok", "completed", Some("failure"));
        let env = [("BOSUN_REQUIRED_CHECKS", "risk-check")];
        let (code, v) = merge_with(&fake, dir.path(), &env);
        assert_eq!(code, want, "{v}");
        let m = v["error"]["message"].as_str().unwrap();
        assert!(m.contains("ci-ok failure"), "{v}");
        assert!(!fake.merged(20));
    }
}

/// The identity-trusting commands refuse a `BOSUN_SESSION` that is not the session's own id or
/// `<own>/<task>` (exit 5, with a fix), before any GitHub call.
#[test]
fn identity_trusting_commands_refuse_a_foreign_session() {
    let dir = repo(&[]);
    let run = |session: &str, args: &[&str]| {
        let out = bosun()
            .current_dir(dir.path())
            .env("CLAUDE_CODE_REMOTE_SESSION_ID", "cse_own")
            .env("BOSUN_SESSION", session)
            .args(args)
            .output()
            .unwrap();
        (out.status.code().unwrap(), one_object(&out.stdout))
    };
    for args in [
        &["merge", "20"][..],
        &["verdict", "post"],
        &["join", "--origin", "local"],
    ] {
        for bad in [
            "session_other",
            "session_other/12",
            "session_own/a/b",
            "session_own/",
        ] {
            let (code, v) = run(bad, args);
            assert_eq!(code, 5, "{args:?} {bad}: {v}");
            assert!(!v["error"]["fix"].as_str().unwrap().is_empty(), "{v}");
        }
        for ok in ["session_own", "session_own/12"] {
            let (code, v) = run(ok, args);
            assert_ne!(v["error"]["fix"].as_str().unwrap_or("").len(), 0, "{v}");
            let msg = v["error"]["message"].as_str().unwrap_or("");
            assert!(
                !msg.contains("is not this session"),
                "{args:?} {ok}: {v} {code}"
            );
        }
    }
}

const SEED_TEST: &str = "#[test]\nfn t() {\n    assert!(true);\n}\n";

/// A PR that deletes `tests/t.rs`, linking task 8 whose `allow` is `allow`.
fn deleting_a_test(allow: &str) -> (FakeGithub, tempfile::TempDir) {
    let dir = repo_from(&[("tests/t.rs", SEED_TEST)], &["tests/t.rs"], &[]);
    let (fake, dir) = setup_dir(false, Some(NO_CI), dir);
    tiny_base(&fake);
    // Deleting a test is R-weaken: it needs the owner, as in `merge_gated_*`.
    let owners = "[[owner]]\ngithub = \"ada\"\n";
    fake.content("governance/owners.toml", "refs/heads/main", owners);
    fake.content("governance/owners.toml", &base_sha(dir.path()), owners);
    fake.issue(
        8,
        "M1/T1: drop",
        &[],
        &format!(
            "<!-- bosun:plan M1/T1 -->\n<!-- bosun:task {{\"item\":\"M1\",\"task\":\"T1\",\"touch\":[\"tests/**\"],\"allow\":{allow}}} -->"
        ),
    );
    fake.pull_set(20, "body", json!("Closes #7\nCloses #8"));
    fake.pull_file(20, "tests/t.rs", "removed", 0, 4, None);
    owner_approves(&fake);
    verdict(&fake);
    (fake, dir)
}

/// The merge's test-integrity uses the PR's allow list, as `test-integrity --pr` does.
#[test]
fn merge_test_integrity_honours_the_linked_tasks_allow_list() {
    let (fake, dir) = deleting_a_test(r#"["delete-test"]"#);
    let (rc, rv) = ready(&fake, dir.path());
    assert_eq!(rc, 0, "{rv}");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
    assert!(fake.merged(20));
}

#[test]
fn merge_test_integrity_without_an_allow_list_still_fails() {
    let (fake, dir) = deleting_a_test("[]");
    let (rc, rv) = ready(&fake, dir.path());
    assert_eq!(rc, 0, "{rv}");
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["test-integrity"]), "{v}");
}

/// The bootstrap PR (the base has no `.bosun/`, no deny.toml): the `deps` gate is neutral there,
/// judged by the PR's base, and its skip counts as done in a merge as its `skipped` stamp does for
/// `--ready`. (A skip for a file the head lacks still fails: `merge_counts_a_skipped_gate_as_failed`.)
#[test]
fn merge_counts_a_bootstrap_neutral_gate_as_done() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "claude/t7"]);
    std::fs::write(dir.path().join("README.md"), "x").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "base"]);
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), NO_CI).unwrap();
    std::fs::write(dir.path().join("deny.toml"), "").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "head"]);
    let (fake, dir) = setup_dir(false, Some(NO_CI), dir);
    let deps = format!("{TINY}[gates.deps]\nbase_requires = [\"deny.toml\"]\ncmd = [\"false\"]\n");
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", &deps);
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 0, "{v}");
}

#[test]
fn merge_refuses_a_bootstrap_skip_when_the_default_branch_has_the_file() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "claude/t7"]);
    std::fs::write(dir.path().join("README.md"), "x").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "base"]);
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), NO_CI).unwrap();
    std::fs::write(dir.path().join("deny.toml"), "").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "head"]);
    let (fake, dir) = setup_dir(false, Some(NO_CI), dir);
    let deps = format!("{TINY}[gates.deps]\nbase_requires = [\"deny.toml\"]\ncmd = [\"false\"]\n");
    fake.content(".bosun/profiles/rust.toml", "refs/heads/main", &deps);
    // The PR's base predates deny.toml, but the default branch has it: no bootstrap to borrow.
    fake.content("deny.toml", "refs/heads/main", "[bans]\n");
    verdict(&fake);
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["deps"]), "{v}");
    assert!(!fake.merged(20));
}

/// A bootstrap PR (its base has no `.bosun/`) that deletes `tests/t.rs`; no task allows it.
fn bootstrap_deleting_a_test() -> (FakeGithub, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "claude/t7"]);
    std::fs::create_dir_all(dir.path().join("tests")).unwrap();
    std::fs::write(dir.path().join("tests/t.rs"), SEED_TEST).unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "base"]);
    std::fs::remove_file(dir.path().join("tests/t.rs")).unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), NO_CI).unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "head"]);
    let (fake, dir) = setup_dir(false, Some(NO_CI), dir);
    // The base had no `.bosun/` at all.
    fake.absent_at(".bosun/bosun.toml", &base_sha(dir.path()));
    let owners = "[[owner]]\ngithub = \"ada\"\n";
    fake.content("governance/owners.toml", "refs/heads/main", owners);
    fake.content("governance/owners.toml", &base_sha(dir.path()), owners);
    fake.pull_file(20, "tests/t.rs", "removed", 0, 4, None);
    owner_approves(&fake);
    verdict(&fake);
    (fake, dir)
}

/// The base is bare but the default branch has `.bosun/bosun.toml`: no bootstrap to borrow, so the
/// deleted test is a finding.
#[test]
fn merge_refuses_the_bootstrap_waiver_when_the_default_branch_has_bosun_toml() {
    let (fake, dir) = bootstrap_deleting_a_test();
    assert_eq!(ready(&fake, dir.path()).0, 0);
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["test-integrity"]), "{v}");
    assert!(!fake.merged(20));
}

/// Same PR, but `.bosun/bosun.toml` is asked of the default branch and the API fails: it counts as
/// present (fail closed), so the waiver is refused.
#[test]
fn merge_refuses_the_bootstrap_waiver_when_the_default_branch_lookup_errors() {
    let (fake, dir) = bootstrap_deleting_a_test();
    assert_eq!(ready(&fake, dir.path()).0, 0);
    // The gates read the default branch's `.bosun/bosun.toml` (overlay), then its profile, then ask
    // whether it has `.bosun/bosun.toml` for the waiver: fail every read of it once the profile is read.
    fake.after_requests(".bosun/profiles/rust.toml", 0, |s| {
        s.fail_paths.push((".bosun/bosun.toml".into(), 500));
    });
    let (code, v) = merge(&fake, dir.path());
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["failed_gates"], json!(["test-integrity"]), "{v}");
    assert!(!fake.merged(20));
}
