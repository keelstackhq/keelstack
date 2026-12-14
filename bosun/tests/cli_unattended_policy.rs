//! `[approvals] policy = "unattended"` (D-033): nothing signs under it, and it parses.
mod common;

use bosun::config::Config;
use bosun::github::b64;
use common::fake::FakeGithub;
use common::{bosun, one_object};
use ring::signature::Ed25519KeyPair;
use serde_json::{Value, json};

const BASE: &str = "base0000";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const MAIN: &str = "refs/heads/main";
const NOW: &str = "2026-12-05T10:00:00Z";
const PLAIN: &str = "@@ -0,0 +1,1 @@\n+x";
const TEXT: &str = "nothing to sign under the unattended policy";

fn config() -> String {
    "project = \"widget\"\n\n[approvals]\npolicy = \"unattended\"\nsigner = true\n\n[checks]\nmode = \"checks\"\napp_id = 4242\napp_slug = \"gate-app\"\n".into()
}

fn pem() -> String {
    let rng = ring::rand::SystemRandom::new();
    let doc = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let label = concat!("PRIVATE", " KEY");
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        b64::encode(doc.as_ref())
    )
}

fn fake() -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull(1, "change", "feature", "x");
    fake.pull_as_issue(1, "change");
    fake.pull_set(1, "head", json!({"sha": HEAD, "ref": "feature"}));
    fake.pull_set(1, "user", json!({"login": "octocat"}));
    fake.content(
        "governance/owners.toml",
        BASE,
        "[[owner]]\ngithub = \"ada\"\n",
    );
    fake.content(".bosun/bosun.toml", BASE, &config());
    fake.content(".bosun/bosun.toml", MAIN, &config());
    fake.pull_file(1, "src/a.rs", "modified", 1, 0, Some(PLAIN));
    fake
}

fn approve(fake: &FakeGithub, extra: &[&str]) -> (i32, Value) {
    let guard = tempfile::tempdir().unwrap();
    let key = guard.path().join("key.pem");
    std::fs::write(&key, pem()).unwrap();
    let target = format!("1@{HEAD}");
    let mut args = vec![
        "approve",
        target.as_str(),
        "--sign-key",
        key.to_str().unwrap(),
    ];
    args.push("--bootstrap");
    args.extend(extra);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_SESSION", "signer-ci-1")
        .args(&args)
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

#[test]
fn the_signer_refuses_under_unattended() {
    let fake = fake();
    let (code, v) = approve(&fake, &["--as", "signer", "--requester", "session_q"]);
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains(TEXT),
        "{v}"
    );
    assert!(!v["error"]["fix"].as_str().unwrap().trim().is_empty());
    assert!(fake.comments_of(1).is_empty());
}

#[test]
fn a_bootstrap_signature_refuses_under_unattended() {
    let fake = fake();
    let (code, v) = approve(&fake, &[]);
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains(TEXT),
        "{v}"
    );
    assert!(fake.comments_of(1).is_empty());
}

#[test]
fn unattended_parses_and_delegation_still_needs_quorum() {
    let ok = "project = \"w\"\n\n[mode]\nname = \"autonomous\"\n\n[approvals]\npolicy = \"unattended\"\n";
    let c = Config::parse(ok, "x").unwrap();
    assert_eq!(c.approvals.policy().name(), "unattended");
    let bad = format!("{ok}owner_delegation = \"all\"\n");
    assert!(Config::parse(&bad, "x").is_err());
}
