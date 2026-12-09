//! `approve --list`: a PR whose head has no `risk-check` status because a gate workflow never
//! started (it ended with `startup_failure`) is listed as waiting (F1, R1-01, R1-02).
mod common;

use common::bosun;
use common::fake::FakeGithub;
use common::one_object;
use serde_json::{Value, json};

const OWNER_TOKEN: &str = "canary-owner-token-7f3a";
const RISK: &str = ".github/workflows/risk.yml";

fn sha(n: u64) -> String {
    format!("{n:040x}")
}

/// Open PR `n` with no status at all on its head.
fn bare(fake: &FakeGithub, n: u64) {
    fake.pull(n, "risky", &format!("b{n}"), "");
    fake.pull_as_issue(n, "risky");
    fake.pull_set(
        n,
        "head",
        json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")}),
    );
}

/// A run of `sha(n)` from `path` named `name` that ended with `conclusion`. The fake lists runs
/// in the order pushed, so push the newest first (as GitHub lists them).
fn run_of(fake: &FakeGithub, n: u64, id: u64, path: &str, name: &str, conclusion: &str) {
    fake.state.lock().unwrap().runs.push(json!({
        "id": id, "head_sha": sha(n), "name": name, "path": path,
        "event": "pull_request_target", "status": "completed", "conclusion": conclusion,
        "pull_requests": [], "html_url": format!("https://github.test/acme/widget/actions/runs/{id}")
    }));
}

fn list(fake: &FakeGithub) -> Value {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_OWNER_TOKEN", OWNER_TOKEN)
        .env("BOSUN_HTTP_MAX_SLEEP_MS", "0")
        .args(["approve", "--list"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    one_object(&out.stdout)
}

fn waiting(v: &Value) -> Vec<Value> {
    v["data"]["waiting"].as_array().cloned().unwrap_or_default()
}

fn why(v: &Value, pr: u64) -> String {
    let w = waiting(v);
    let e = w.iter().find(|e| e["pr"] == pr).expect("pr waiting");
    e["why"].as_str().unwrap().to_string()
}

#[test]
fn a_no_status_and_a_startup_failure_of_the_risk_workflow_is_waiting() {
    let fake = FakeGithub::start();
    bare(&fake, 2);
    run_of(&fake, 2, 1001, RISK, "risk\n<b>x</b>", "startup_failure");
    let v = list(&fake);
    let why = why(&v, 2);
    assert!(why.starts_with("no risk-check on this head"), "{why}");
    assert!(why.contains("`risk <b>x</b>`"), "name inert: {why}");
    assert!(why.contains("`startup_failure`"), "{why}");
    assert!(why.contains("Settings > Actions"), "{why}");
    assert!(why.contains("pull_request_target"), "{why}");
    assert!(v["data"]["ready"].as_array().is_none_or(|r| r.is_empty()));
}

#[test]
fn b_a_newer_successful_run_of_the_same_workflow_is_not_listed() {
    let fake = FakeGithub::start();
    bare(&fake, 2);
    run_of(&fake, 2, 1002, RISK, "risk", "success");
    run_of(&fake, 2, 1001, RISK, "risk", "startup_failure");
    let v = list(&fake);
    assert!(waiting(&v).is_empty(), "{v}");
}

#[test]
fn c_a_startup_failure_of_a_workflow_that_is_not_a_gate_is_not_listed() {
    let fake = FakeGithub::start();
    bare(&fake, 2);
    run_of(
        &fake,
        2,
        1001,
        ".github/workflows/ci.yml",
        "ci",
        "startup_failure",
    );
    run_of(
        &fake,
        2,
        1000,
        ".github/workflows/nightly.yml",
        "risk",
        "startup_failure",
    );
    let v = list(&fake);
    assert!(waiting(&v).is_empty(), "{v}");
}

#[test]
fn d_non_adjacent_repeats_are_named_once() {
    let fake = FakeGithub::start();
    bare(&fake, 2);
    // Same path twice, not adjacent; the same name on two gate workflows, not adjacent.
    run_of(&fake, 2, 1005, RISK, "gate", "startup_failure");
    run_of(
        &fake,
        2,
        1004,
        ".github/workflows/review.yml",
        "review",
        "startup_failure",
    );
    run_of(
        &fake,
        2,
        1003,
        ".github/workflows/verdict.yml",
        "gate",
        "startup_failure",
    );
    run_of(&fake, 2, 1002, RISK, "gate", "startup_failure");
    let why = why(&list(&fake), 2);
    assert_eq!(why.matches("`gate`").count(), 1, "{why}");
    assert_eq!(why.matches("`review`").count(), 1, "{why}");
}

#[test]
fn e_no_status_and_no_such_run_is_not_listed_with_one_runs_read_per_bare_pr() {
    let fake = FakeGithub::start();
    bare(&fake, 2);
    run_of(&fake, 2, 1001, RISK, "risk", "failure");
    // PR 3 has a risk-check status: its runs are never read.
    bare(&fake, 3);
    fake.status(&sha(3), "risk-check", "success", "low risk");
    let v = list(&fake);
    assert!(waiting(&v).is_empty(), "{v}");
    let reads: Vec<String> = (fake.requests().into_iter())
        .filter(|r| r.method == "GET" && r.path.ends_with("/actions/runs"))
        .map(|r| r.query)
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(reads[0].contains(&sha(2)), "{reads:?}");
}
