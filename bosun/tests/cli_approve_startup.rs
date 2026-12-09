//! `approve --list`: a waiting PR names a gate workflow that failed to start on its head (S12a).
mod common;

use common::bosun;
use common::fake::FakeGithub;
use common::one_object;
use serde_json::{Value, json};

const OWNER_TOKEN: &str = "canary-owner-token-7f3a";
const OLD_WHY: &str = "risk-check pending or errored: comment `/bosun recheck` (or re-run the risk workflow) if it stays";

fn sha(n: u64) -> String {
    format!("{n:040x}")
}

/// PR `n` whose risk-check status (by the Actions token) is still pending.
fn pending(fake: &FakeGithub, n: u64) {
    fake.pull(n, "risky", &format!("b{n}"), "");
    fake.pull_as_issue(n, "risky");
    fake.pull_set(
        n,
        "head",
        json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")}),
    );
    fake.status(&sha(n), "risk-check", "pending", "running");
}

/// A run of `sha(n)` named `name` that ended with `conclusion`.
fn run_of(fake: &FakeGithub, n: u64, id: u64, name: &str, conclusion: &str) {
    fake.state.lock().unwrap().runs.push(json!({
        "id": id, "head_sha": sha(n), "name": name, "path": ".github/workflows/risk.yml",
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

fn why(v: &Value, pr: u64) -> String {
    let w = v["data"]["waiting"].as_array().unwrap();
    let e = w.iter().find(|e| e["pr"] == pr).expect("pr waiting");
    e["why"].as_str().unwrap().to_string()
}

#[test]
fn a_startup_failure_on_the_head_is_named_in_why() {
    let fake = FakeGithub::start();
    pending(&fake, 2);
    run_of(&fake, 2, 1001, "risk\n<b>x</b>", "startup_failure");
    run_of(&fake, 2, 1002, "ci", "success");
    let why = why(&list(&fake), 2);
    assert!(why.starts_with(OLD_WHY), "{why}");
    assert!(why.contains("`startup_failure`"), "{why}");
    assert!(
        why.contains("`risk <b>x</b>`"),
        "name goes through inert: {why}"
    );
    assert!(why.contains("Settings > Actions"), "{why}");
    assert!(why.contains("pull_request_target"), "{why}");
    assert!(!why.contains("`ci`"), "{why}");
}

#[test]
fn no_startup_failure_or_a_failed_runs_read_leaves_the_old_why() {
    let fake = FakeGithub::start();
    pending(&fake, 2);
    run_of(&fake, 2, 1001, "risk", "failure");
    assert_eq!(why(&list(&fake), 2), OLD_WHY);

    let fake = FakeGithub::start();
    pending(&fake, 2);
    run_of(&fake, 2, 1001, "risk", "startup_failure");
    fake.fail_path("/actions/runs", 500);
    assert_eq!(why(&list(&fake), 2), OLD_WHY);
}
