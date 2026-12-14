//! The turn-on guard (D-033): a PR whose head sets `policy = "unattended"` (or whose head config
//! does not parse) in `.bosun/bosun.toml` waits for the owner's own approval.
mod common;

use bosun::github::b64;
use common::fake::FakeGithub;
use common::{bosun, lease_note, one_object, run};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};

const BASE: &str = "base0000";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const MAIN: &str = "refs/heads/main";
const NOW: &str = "2026-12-05T10:00:00Z";
const PLAIN: &str = "@@ -0,0 +1,1 @@\n+x";
const CFG: &str = ".bosun/bosun.toml";
const WAITING: &str = "high risk, owner approval needed";

struct Key(Ed25519KeyPair, String);

fn key() -> Key {
    let rng = ring::rand::SystemRandom::new();
    let doc = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let label = concat!("PRIVATE", " KEY");
    let pem = format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        b64::encode(doc.as_ref())
    );
    Key(Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap(), pem)
}

fn config(policy: &str, extra: &str) -> String {
    format!("project = \"widget\"\n\n[approvals]\npolicy = \"{policy}\"\n{extra}")
}

fn verdict_of(session: &str) -> String {
    let r = json!({"bosun": "verdict", "session": session, "head_sha": HEAD,
        "approved": true, "confidence": 0.95, "major": 0});
    format!("Review verdict: approve 0.95, 0 blocker.\n\n{r}")
}

/// PR 1 at HEAD changing `files`; base config `base`, head config `head` (None: not set).
fn pr(k: &Key, files: &[&str], base: &str, head: Option<&str>) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull(1, "change", "feature", "Closes #7");
    fake.pull_as_issue(1, "change");
    fake.pull_set(1, "head", json!({"sha": HEAD, "ref": "feature"}));
    fake.issue(7, "task", &[], "task\n<!-- bosun:task {} -->");
    fake.comment_by(
        7,
        "octocat",
        &lease_note("session_w", "2026-12-06T12:00:00Z", "src/**"),
    );
    fake.content(
        "governance/owners.toml",
        BASE,
        "[[owner]]\ngithub = \"ada\"\n",
    );
    let public = b64::encode(k.0.public_key().as_ref());
    fake.content(
        ".bosun/approvers.toml",
        MAIN,
        &format!("[[key]]\nid = \"k1\"\ned25519 = \"{public}\"\n"),
    );
    fake.content(CFG, BASE, base);
    fake.content(CFG, MAIN, base);
    if let Some(h) = head {
        fake.content(CFG, HEAD, h);
    }
    for f in files {
        fake.pull_file(1, f, "modified", 1, 0, Some(PLAIN));
    }
    fake
}

fn verdicts(fake: &FakeGithub) {
    for s in ["session_r", "session_s"] {
        fake.comment_by(1, "github-actions[bot]", &verdict_of(s));
    }
}

fn signed(fake: &FakeGithub, k: &Key) {
    verdicts(fake);
    let msg = format!("bosun-autonomous v1 acme/widget#1 {HEAD}");
    let s = b64::encode(k.0.sign(msg.as_bytes()).as_ref());
    let body = format!("/bosun approve {HEAD} autonomous\nbosun-sig ed25519 k1 {s}");
    fake.comment_by(1, "claude", &body);
    fake.last_comment(|c| c.via_app = Some("claude".into()));
}

fn check(fake: &FakeGithub) -> (i32, Value) {
    run(fake, "session_test", NOW, &["risk-check", "1"])
}

/// risk-check's stderr, where the trust-root cause is logged.
fn stderr_of(fake: &FakeGithub) -> String {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_SESSION", "session_test")
        .args(["risk-check", "1"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).to_string()
}

const CAUSE: &str = "the head turns on the unattended policy (D-033)";

fn description(fake: &FakeGithub) -> String {
    let s = fake.statuses_of(HEAD);
    let s = s
        .iter()
        .rev()
        .find(|s| s["context"] == "risk-check")
        .unwrap();
    s["description"].as_str().unwrap().to_string()
}

fn delegated() -> String {
    config("quorum", "owner_delegation = \"all\"\n")
}

#[test]
fn turning_it_on_waits_for_the_owner_even_with_delegation_signature_and_verdicts() {
    let k = key();
    let fake = pr(&k, &[CFG], &delegated(), Some(&config("unattended", "")));
    signed(&fake, &k);
    assert!(stderr_of(&fake).contains(CAUSE));
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert!(
        description(&fake).starts_with(WAITING),
        "{}",
        description(&fake)
    );
    let root = v["data"]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["rule"] == "R-trust")
        .unwrap_or_else(|| panic!("{v}"));
    assert!(root["evidence"].to_string().contains(CFG), "{v}");
    fake.comment_by(1, "ada", &format!("/bosun approve {HEAD}"));
    let (code, v) = check(&fake);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn a_head_config_that_does_not_parse_counts_as_turning_it_on() {
    let k = key();
    let fake = pr(&k, &[CFG], &delegated(), Some("this is [not toml"));
    signed(&fake, &k);
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
}

#[test]
fn the_guard_is_silent_when_the_config_is_not_a_pr_file() {
    let k = key();
    let fake = pr(
        &k,
        &["src/a.rs"],
        &delegated(),
        Some(&config("unattended", "")),
    );
    signed(&fake, &k);
    assert!(!stderr_of(&fake).contains(CAUSE));
    let (code, v) = check(&fake);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn turning_it_off_is_free() {
    let k = key();
    let fake = pr(
        &k,
        &[CFG],
        &config("unattended", ""),
        Some(&config("quorum", "")),
    );
    assert!(!stderr_of(&fake).contains(CAUSE));
}

#[test]
fn the_guard_applies_under_every_base_policy() {
    let k = key();
    let fake = pr(
        &k,
        &[CFG],
        &config("owner", ""),
        Some(&config("unattended", "")),
    );
    let (code, v) = check(&fake);
    assert_eq!(code, 5, "{v}");
    assert!(description(&fake).starts_with(WAITING));
}

#[test]
fn a_bootstrap_signature_on_the_turn_on_pr_is_refused() {
    let k = key();
    let fake = pr(&k, &[CFG], &delegated(), Some(&config("unattended", "")));
    verdicts(&fake);
    let guard = tempfile::tempdir().unwrap();
    let path = guard.path().join("key.pem");
    std::fs::write(&path, &k.1).unwrap();
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_SESSION", "session_o")
        .env("CCR_AGENT_PROXY_ENABLED", "true")
        .args(["approve", &format!("1@{HEAD}"), "--bootstrap", "--print"])
        .arg("--sign-key")
        .arg(&path)
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code().unwrap(), 1, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("turns on the unattended policy"),
        "{v}"
    );
}
