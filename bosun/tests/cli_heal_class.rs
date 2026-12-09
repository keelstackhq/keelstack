//! F5: `bosun heal` on a red main names the class of the red run and asks the owner when no code
//! change fixes it (a gate-skipped run, a run that never started), without a revert walk.
mod common;

use std::path::Path;
use std::process::Command;

use bosun::core::ci_class::Class;
use bosun::core::heal::{MainAction, RedMain, decide_main};
use common::fake::FakeGithub;
use common::{bosun, one_object};
use serde_json::{Value, json};

const NOW: &str = "2026-11-12T12:00:00Z";
const ACTIONS: &str = "github-actions";
const PR_ONLY: &str = "[mode]\nname = \"steady\"\nbrake = \"off\"\n";
const RUN: u64 = 77;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A bare origin and a clone: main has "initial", then PR 5 adds `broken`.
fn repo() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let tmp = tempfile::tempdir().unwrap();
    let (origin, clone) = (tmp.path().join("o.git"), tmp.path().join("c"));
    std::fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let url = format!("file://{}", origin.display());
    Command::new("git")
        .args(["clone", "-q", &url])
        .arg(&clone)
        .output()
        .unwrap();
    git(&clone, &["checkout", "-q", "-B", "main"]);
    let mut sha = String::new();
    for f in ["init.txt", "broken"] {
        std::fs::write(clone.join(f), "x\n").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-q", "-m", f]);
        sha = git(&clone, &["rev-parse", "HEAD"]);
    }
    git(&clone, &["push", "-q", "-u", "origin", "main"]);
    (tmp, clone, sha)
}

fn merged(fake: &FakeGithub, n: u64, sha: &str, ci: &str, at: &str) {
    fake.pull(n, &format!("PR {n}"), &format!("claude/{n}"), "");
    fake.pull_merged(n, sha);
    fake.pull_set(n, "merged_at", json!(at));
    fake.pull_set(n, "updated_at", json!(at));
    fake.pull_set(n, "changed_files", 1.into());
    fake.check_run_by(sha, "ci-ok", ci, ACTIONS);
    fake.pull_commit_shas(n, &[&format!("sha{n}")]);
    fake.check_run_by(
        &format!("sha{n}"),
        "ci-ok",
        if n == 5 { "failure" } else { "success" },
        ACTIONS,
    );
}

/// Red main; #4 merged green, #5 (adds `broken`) merged red.
fn world(sha5: &str) -> FakeGithub {
    world_ci(sha5, "failure")
}

/// As [`world`], with `ci-ok` of #5's merge commit ending in `ci`.
fn world_ci(sha5: &str, ci: &str) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.issue(3, "main is red", &["bosun:main-red"], "");
    merged(&fake, 4, "good4", "success", "2026-11-10T10:00:00Z");
    merged(&fake, 5, sha5, ci, "2026-11-11T10:00:00Z");
    fake.pull_file(5, "broken", "added", 1, 0, Some("@@ -0,0 +1 @@\n+x"));
    fake.status("sha5", "risk-check", "success", "normal risk");
    fake
}

/// The red run of `sha` (workflow file `path`, run conclusion `conclusion`) with its jobs.
fn red_run(fake: &FakeGithub, sha: &str, path: &str, conclusion: &str, jobs: Value) {
    run_as(fake, RUN, sha, path, conclusion, jobs);
}

/// Workflow run `id` of `sha`, listed after the runs already there.
fn run_as(fake: &FakeGithub, id: u64, sha: &str, path: &str, conclusion: &str, jobs: Value) {
    let mut s = fake.state.lock().unwrap();
    s.runs.push(
        json!({"id": id, "head_sha": sha, "path": path, "name": "CI",
        "event": "push", "status": "completed", "conclusion": conclusion,
        "html_url": format!("https://github.test/acme/widget/actions/runs/{id}")}),
    );
    let mut r = common::fake::verdict_run_json(id);
    r["path"] = json!(path);
    r["run_attempt"] = json!(1);
    s.verdict_runs.insert(id, r);
    s.verdict_jobs.insert((id, 1), jobs);
}

fn heal(fake: &FakeGithub, dir: &Path) -> Value {
    std::fs::create_dir_all(dir.join(".bosun")).unwrap();
    std::fs::write(dir.join(".bosun/bosun.toml"), PR_ONLY).unwrap();
    fake.content(".bosun/bosun.toml", "main", PR_ONLY);
    let out = bosun()
        .current_dir(dir)
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_NOW", NOW)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .arg("heal")
        .output()
        .unwrap();
    one_object(&out.stdout)
}

fn pull_numbers(fake: &FakeGithub) -> Vec<u64> {
    let s = fake.state.lock().unwrap();
    s.pulls
        .iter()
        .filter_map(|p| p["number"].as_u64())
        .collect()
}

fn assert_today(v: &Value, fake: &FakeGithub) {
    assert_eq!(v["exit_code"], 0, "{v}");
    let row = &v["data"]["main"];
    assert_eq!(
        (row["action"].as_str(), row["pr"].as_u64()),
        (Some("revert"), Some(5)),
        "{v}"
    );
    assert!(fake.pull_is_draft(row["revert_pr"].as_u64().unwrap()));
}

#[test]
fn a_test_class_red_run_heals_as_today_and_names_the_class() {
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    let jobs = json!([
        {"name": "ci", "conclusion": "failure", "steps": [
            {"name": "cargo test", "conclusion": "failure"}]},
        {"name": "ci-ok", "conclusion": "failure", "steps": [
            {"name": "check", "conclusion": "failure"}]}]);
    red_run(&fake, &sha, ".github/workflows/ci.yml", "failure", jobs);
    let v = heal(&fake, &dir);
    assert_today(&v, &fake);
    assert_eq!(v["data"]["main"]["class"], "test", "{v}");
}

#[test]
fn a_gate_skipped_run_asks_the_owner_without_a_revert() {
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    let jobs = json!([
        {"name": "ci-bosun", "conclusion": "skipped", "steps": []},
        {"name": "ci-ok", "conclusion": "failure", "steps": [
            {"name": "check", "conclusion": "failure"}]}]);
    red_run(&fake, &sha, ".github/workflows/c`i.yml", "failure", jobs);
    let before = pull_numbers(&fake);
    let v = heal(&fake, &dir);
    assert_eq!(v["exit_code"], 5, "{v}");
    assert_eq!(v["error"]["kind"], "needs-human", "{v}");
    assert_eq!(v["data"]["main"]["class"], "gate-skipped", "{v}");
    let row = &v["data"]["main"];
    assert_eq!(row["action"], "ask-owner", "{v}");
    assert!(row["revert_pr"].is_null() && row["pr"].is_null(), "{v}");
    let why = row["why"].as_str().unwrap();
    // The workflow is named inert, in a code span (the backtick cannot end it early).
    assert!(why.contains("`.github/workflows/cˋi.yml`"), "{why}");
    assert!(why.contains("ask the owner"), "{why}");
    let msg = v["error"]["message"].as_str().unwrap();
    assert!(msg.contains("`.github/workflows/cˋi.yml`"), "{msg}");
    assert!(!v["error"]["fix"].as_str().unwrap().is_empty());
    assert_eq!(pull_numbers(&fake), before, "no revert PR is opened");
}

#[test]
fn a_run_that_never_started_asks_the_owner() {
    let (_t, dir, sha) = repo();
    // The red `ci-ok` itself never started, so the run that never started is its run.
    let fake = world_ci(&sha, "startup_failure");
    red_run(
        &fake,
        &sha,
        ".github/workflows/ci.yml",
        "startup_failure",
        json!([]),
    );
    let before = pull_numbers(&fake);
    let v = heal(&fake, &dir);
    assert_eq!(v["exit_code"], 5, "{v}");
    assert_eq!(v["data"]["main"]["class"], "infra-startup", "{v}");
    assert_eq!(v["data"]["main"]["action"], "ask-owner", "{v}");
    let why = v["data"]["main"]["why"].as_str().unwrap();
    assert!(why.contains("`.github/workflows/ci.yml`"), "{why}");
    assert_eq!(pull_numbers(&fake), before, "no revert PR is opened");
}

#[test]
fn an_unknown_class_heals_as_today() {
    // No workflow run to read: the class is unknown.
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    let v = heal(&fake, &dir);
    assert_today(&v, &fake);
    assert_eq!(v["data"]["main"]["class"], "unknown", "{v}");

    // A run whose jobs say nothing either way.
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    let jobs = json!([{"name": "ci", "conclusion": "success", "steps": []}]);
    red_run(&fake, &sha, ".github/workflows/ci.yml", "failure", jobs);
    let v = heal(&fake, &dir);
    assert_today(&v, &fake);
    assert_eq!(v["data"]["main"]["class"], "unknown", "{v}");
}

/// A failed `ci-ok` job run of a test failure (the run that owns the red `ci-ok`).
fn test_jobs() -> Value {
    json!([
        {"name": "ci", "conclusion": "failure", "steps": [
            {"name": "cargo test", "conclusion": "failure"}]},
        {"name": "ci-ok", "conclusion": "failure", "steps": [
            {"name": "check", "conclusion": "failure"}]}])
}

#[test]
fn a_green_ci_ok_with_an_unrelated_startup_failure_does_not_ask_the_owner() {
    // ci-ok of the newest merge is green; another workflow never started on that sha.
    let (_t, dir, sha) = repo();
    let fake = world_ci(&sha, "success");
    red_run(
        &fake,
        &sha,
        ".github/workflows/release.yml",
        "startup_failure",
        json!([]),
    );
    let before = pull_numbers(&fake);
    let v = heal(&fake, &dir);
    assert_eq!(v["exit_code"], 0, "{v}");
    let row = &v["data"]["main"];
    assert_eq!(row["action"], "skip", "{v}");
    assert_eq!(row["why"], "the newest merge is not red (yet)", "{v}");
    assert!(v["error"].is_null(), "{v}");
    assert_eq!(pull_numbers(&fake), before, "no revert PR is opened");
}

#[test]
fn the_run_that_owns_the_red_ci_ok_is_classified_not_the_first_red_run() {
    // Listed first: a startup_failure of another workflow and a red main-health run without
    // an aggregator. The red ci-ok belongs to the CI run with a failed test: heal as today.
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    run_as(
        &fake,
        70,
        &sha,
        ".github/workflows/release.yml",
        "startup_failure",
        json!([]),
    );
    let health = json!([{"name": "health", "conclusion": "failure", "steps": [
        {"name": "check", "conclusion": "failure"}]}]);
    run_as(
        &fake,
        71,
        &sha,
        ".github/workflows/main-health.yml",
        "failure",
        health,
    );
    red_run(
        &fake,
        &sha,
        ".github/workflows/ci.yml",
        "failure",
        test_jobs(),
    );
    let v = heal(&fake, &dir);
    assert_today(&v, &fake);
    assert_eq!(v["data"]["main"]["class"], "test", "{v}");
}

/// Task #7 with a live lease and its open PR #30 failing `ci-ok`: heal notifies the holder.
fn red_pr_row(fake: &FakeGithub) {
    fake.issue(7, "Task seven", &["bosun:state/review"], "");
    let live = "2026-11-12T12:20:00Z";
    fake.comment(7, &common::lease_note("session_w", live, "src/x.rs"));
    fake.comment(7, r#"{"bosun":"task-pr","session":"session_w","pr":30}"#);
    fake.pull(30, "PR 30", "feat/7", "Closes #7");
    fake.pull_as_issue(30, "PR 30");
    fake.pull_commit_shas(30, &["sha30"]);
    fake.check_run_by("sha30", "ci", "failure", ACTIONS);
    fake.check_run_by("sha30", "ci-ok", "failure", ACTIONS);
    fake.run_with_job("sha30", "ci", "failure", "error[E0308]: mismatched types");
}

fn gate_skipped_jobs() -> Value {
    json!([
        {"name": "ci-bosun", "conclusion": "skipped", "steps": []},
        {"name": "ci-ok", "conclusion": "failure", "steps": [
            {"name": "check", "conclusion": "failure"}]}])
}

#[test]
fn ask_owner_with_pr_calls_exits_0_and_keeps_the_calls() {
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    red_pr_row(&fake);
    red_run(
        &fake,
        &sha,
        ".github/workflows/ci.yml",
        "failure",
        gate_skipped_jobs(),
    );
    let before = pull_numbers(&fake);
    let v = heal(&fake, &dir);
    assert_eq!(v["exit_code"], 0, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    let row = &v["data"]["main"];
    assert_eq!(row["action"], "ask-owner", "{v}");
    assert_eq!(row["class"], "gate-skipped", "{v}");
    assert!(
        row["why"].as_str().unwrap().contains("ask the owner"),
        "{v}"
    );
    assert_eq!(v["data"]["prs"][0]["action"], "notify", "{v}");
    assert_eq!(v["next"][0]["tool"], "send_message", "{v}");
    assert_eq!(v["next"][0]["args"]["session_id"], "session_w", "{v}");
    assert_eq!(pull_numbers(&fake), before, "no revert PR is opened");
}

#[test]
fn ask_owner_without_pr_calls_exits_5() {
    let (_t, dir, sha) = repo();
    let fake = world(&sha);
    red_run(
        &fake,
        &sha,
        ".github/workflows/ci.yml",
        "failure",
        gate_skipped_jobs(),
    );
    let v = heal(&fake, &dir);
    assert_eq!(v["exit_code"], 5, "{v}");
    assert_eq!(v["error"]["kind"], "needs-human", "{v}");
    assert_eq!(v["data"]["main"]["action"], "ask-owner", "{v}");
    assert_eq!(v["next"], json!([]), "{v}");
}

#[test]
fn decide_main_asks_the_owner_only_when_no_code_change_helps() {
    let ask = |c| {
        decide_main(&RedMain {
            class: c,
            workflow: "ci.yml",
        })
    };
    for c in [Class::GateSkipped, Class::InfraStartup] {
        match ask(c) {
            MainAction::AskOwner(w) => {
                assert!(w.contains("`ci.yml`"), "{w}");
                assert!(w.contains(c.as_str()), "{w}");
            }
            a => panic!("{c:?}: {a:?}"),
        }
    }
    // A run that never started may come from a PR that changed the workflow file.
    match ask(Class::InfraStartup) {
        MainAction::AskOwner(w) => assert!(w.contains("revert"), "{w}"),
        a => panic!("{a:?}"),
    }
    for c in [Class::Test, Class::Unknown, Class::CancelledSuperseded] {
        assert_eq!(ask(c), MainAction::Walk, "{c:?}");
    }
    // An empty workflow name is still named.
    let w = decide_main(&RedMain {
        class: Class::GateSkipped,
        workflow: "",
    });
    assert!(matches!(w, MainAction::AskOwner(w) if w.contains("(unnamed workflow)")));
}
