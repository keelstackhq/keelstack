//! The unattended policy (D-033) in risk-check: a sensitive PR passes with a notice, five hard
//! stops and a halt go to the owner, and the policy is read at the PR's base.
mod common;

use common::fake::FakeGithub;
use common::run;
use serde_json::{Value, json};

const BASE: &str = "base0000";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const MAIN: &str = "refs/heads/main";
const NOW: &str = "2026-12-05T10:00:00Z";
const PLAIN: &str = "@@ -0,0 +1,1 @@\n+x";
const NOTICE: &str = "sensitive files touched, no approval needed (unattended, D-033): ";
const STOP: &str = "high risk, owner approval needed (unattended stop: ";
const UNATTENDED: &str = "project = \"widget\"\n\n[approvals]\npolicy = \"unattended\"\n";

/// PR 1 (no `Closes`, no signature, no verdict) at HEAD changing `file`, base policy unattended.
fn pr(file: &str) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull(1, "change", "feature", "");
    fake.pull_as_issue(1, "change");
    fake.pull_set(1, "head", json!({"sha": HEAD, "ref": "feature"}));
    fake.content(
        "governance/owners.toml",
        BASE,
        "[[owner]]\ngithub = \"ada\"\n",
    );
    fake.content(".bosun/bosun.toml", BASE, UNATTENDED);
    fake.content(".bosun/bosun.toml", MAIN, UNATTENDED);
    // The judging code of bosun itself is a trust-root file only where this marker exists.
    fake.content("bosun/src/cli/risk_check.rs", BASE, "// marker");
    fake.pull_file(1, file, "modified", 1, 0, Some(PLAIN));
    fake
}

fn check(fake: &FakeGithub) -> (i32, Value) {
    run(fake, "session_test", NOW, &["risk-check", "1"])
}

fn status(fake: &FakeGithub) -> Value {
    let s = fake.statuses_of(HEAD);
    s.into_iter()
        .rev()
        .find(|s| s["context"] == "risk-check")
        .unwrap()
}

fn description(fake: &FakeGithub) -> String {
    status(fake)["description"].as_str().unwrap().to_string()
}

fn owner_passes(fake: &FakeGithub) {
    fake.comment_by(1, "ada", &format!("/bosun approve {HEAD}"));
    let (code, v) = check(fake);
    assert_eq!(code, 0, "{v}");
    assert_eq!(status(fake)["state"], "success");
}

#[test]
fn a_sensitive_pr_passes_with_a_notice() {
    for file in [
        ".github/workflows/ci.yml",
        ".bosun/risk.toml",
        "bosun/src/core/risk.rs",
        "governance/owners.toml",
    ] {
        let fake = pr(file);
        let (code, v) = check(&fake);
        assert_eq!(code, 0, "{file}: {v}");
        assert_eq!(status(&fake)["state"], "success", "{file}");
        let d = description(&fake);
        assert!(d.starts_with(NOTICE), "{file}: {d}");
        assert!(d.contains("R-"), "{file}: {d}");
        assert_eq!(v["data"]["notice"], true, "{file}: {v}");
        assert_eq!(v["data"]["stops"], json!([]), "{file}: {v}");
        assert_eq!(v["data"]["policy"], "unattended", "{file}: {v}");
    }
}

#[test]
fn a_plain_file_is_normal_risk_without_a_notice() {
    let fake = pr("docs/readme.md");
    let (code, v) = check(&fake);
    assert_eq!(code, 0, "{v}");
    assert_eq!(description(&fake), "normal risk");
    assert!(v["data"].get("notice").is_none(), "{v}");
}

#[test]
fn a_binary_file_without_a_patch_is_a_notice_not_a_stop() {
    let fake = pr("docs/readme.md");
    fake.pull_file(1, ".github/workflows/ci.yml", "modified", 0, 0, None);
    let (code, v) = check(&fake);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["notice"], true, "{v}");
}

fn stop(fake: &FakeGithub, what: &str) {
    let (code, v) = check(fake);
    assert_eq!(code, 5, "{what}: {v}");
    assert_eq!(status(fake)["state"], "failure", "{what}");
    assert!(
        description(fake).starts_with(STOP),
        "{what}: {}",
        description(fake)
    );
    assert_eq!(v["data"]["notice"], false, "{what}: {v}");
    owner_passes(fake);
}

#[test]
fn a_secret_stops() {
    let fake = pr("docs/notes.txt");
    let pem = format!(
        "@@ -0,0 +1,1 @@\n+-----BEGIN {} {}-----",
        "RSA",
        concat!("PRIVATE", " KEY")
    );
    fake.pull_file(1, "docs/notes.txt", "modified", 1, 0, Some(&pem));
    stop(&fake, "secret");
}

#[test]
fn an_incomplete_listing_stops() {
    let fake = pr("docs/readme.md");
    fake.pull_set(1, "changed_files", json!(9));
    stop(&fake, "listing");
}

#[test]
fn prod_write_stops() {
    let fake = pr("docs/readme.md");
    fake.pull_set(
        1,
        "labels",
        json!([{"name": "bosun:capability/prod-write"}]),
    );
    stop(&fake, "prod-write");
}

#[test]
fn a_base_config_that_does_not_parse_stops() {
    let fake = pr("docs/readme.md");
    fake.content(".bosun/bosun.toml", BASE, "this is [not toml");
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert_eq!(status(&fake)["state"], "failure");
    owner_passes(&fake);
}

#[test]
fn a_halt_goes_to_the_owner() {
    let fake = pr(".github/workflows/ci.yml");
    fake.variable("BOSUN_HALT", "1");
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert!(
        description(&fake).starts_with("high risk, unattended (D-033): bosun is halted"),
        "{}",
        description(&fake)
    );
    owner_passes(&fake);
}

#[test]
fn an_unreadable_halt_state_goes_to_the_owner() {
    let fake = pr(".github/workflows/ci.yml");
    fake.fail_path("/issues", 500);
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert!(
        description(&fake)
            .starts_with("high risk, unattended (D-033): cannot tell whether bosun is halted"),
        "{}",
        description(&fake)
    );
    owner_passes(&fake);
}

#[test]
fn the_policy_is_read_at_base_not_head() {
    let fake = pr(".github/workflows/ci.yml");
    fake.content(
        ".bosun/bosun.toml",
        BASE,
        "project = \"widget\"\n\n[approvals]\npolicy = \"quorum\"\n",
    );
    fake.content(".bosun/bosun.toml", HEAD, UNATTENDED);
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert!(
        description(&fake).starts_with("high risk"),
        "{}",
        description(&fake)
    );
    assert!(v["data"].get("notice").is_none(), "{v}");
}

#[test]
fn an_owner_comment_clears_an_escalated_verdict_on_a_notice_pr() {
    let fake = pr(".github/workflows/ci.yml");
    fake.status(
        HEAD,
        "review-verdict",
        "failure",
        "escalated to the owner (approvable): approve 0.95 (approves at 0.85), 0 blocker, 0 major",
    );
    fake.comment_by(1, "ada", &format!("/bosun approve {HEAD}"));
    let (code, v) = check(&fake);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["verdict_cleared_by"], "ada", "{v}");
}
