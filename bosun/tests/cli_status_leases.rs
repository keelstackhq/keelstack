//! `bosun status` keeps every live lease (R2-04);
//! `bosun approve --list` reads the rules once per base branch (R1-08).

mod common;

use common::fake::FakeGithub;
use common::{bosun, lease_note, one_object, run};
use serde_json::json;

const T0: &str = "2026-10-22T10:00:00Z";

#[test]
fn an_issue_with_an_inactive_and_an_active_state_label_keeps_its_lease() {
    let fake = FakeGithub::start();
    fake.issue(10, "t", &["bosun:state/ready", "bosun:state/building"], "");
    fake.comment(
        10,
        &lease_note("session_b", "2026-10-22T10:20:00Z", "src/a/**"),
    );
    fake.issue(11, "t", &["bosun:state/planned", "bosun:state/claimed"], "");
    fake.comment(
        11,
        &lease_note("session_c", "2026-10-22T10:30:00Z", "src/b/**"),
    );
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["data"]["leases"],
        json!([
            {"issue": 10, "session": "session_b", "expires": "2026-10-22T10:20:00Z",
             "touch": ["src/a/**"]},
            {"issue": 11, "session": "session_c", "expires": "2026-10-22T10:30:00Z",
             "touch": ["src/b/**"]}
        ]),
        "{v}"
    );
    // The counts still file each issue under its first state.
    assert_eq!(
        v["data"]["issues_by_state"],
        json!({"planned": 1, "ready": 1}),
        "{v}"
    );
}

/// A 40-hex head sha for PR `n`.
fn sha(n: u64) -> String {
    format!("{n:040x}")
}

/// PR `n` on `main` at base `base`, ready for the owner (risk-check waits, verdict and ci-ok
/// green).
fn ready(fake: &FakeGithub, n: u64, base: &str) {
    fake.pull(n, "gov change", &format!("b{n}"), "");
    fake.pull_as_issue(n, "gov change");
    fake.pull_set(
        n,
        "head",
        json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")}),
    );
    fake.pull_set(n, "base", json!({"sha": base, "ref": "main"}));
    fake.status(
        &sha(n),
        "risk-check",
        "failure",
        "high risk, owner approval needed: R-gov",
    );
    fake.compare_file(base, &sha(n), &format!("governance/f{n}.toml"), "@@");
    fake.status(&sha(n), "review-verdict", "success", "approved");
    fake.check_run(&sha(n), "ci-ok", "completed", Some("success"));
}

#[test]
fn list_reads_the_rules_once_per_base_branch() {
    let fake = FakeGithub::start();
    ready(&fake, 1, "base1111");
    ready(&fake, 2, "base2222");
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_OWNER_TOKEN", "owner-token-f6")
        .env("BOSUN_HTTP_MAX_SLEEP_MS", "0")
        .args(["approve", "--list"])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(v["exit_code"], 0, "{v}");
    let ready = v["data"]["ready"].as_array().unwrap();
    assert_eq!(ready.len(), 2, "{v}");
    for item in ready {
        assert_eq!(item["rules"][0]["id"], "R-gov", "{item}");
        assert_ne!(item["rules"][0]["why"], "unknown rule", "{item}");
    }
    let config_reads: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| r.method == "GET" && r.path.contains("/contents/.bosun/bosun.toml"))
        .map(|r| r.query)
        .collect();
    // The rules are read at the base branch, not at each PR's base sha: one read for both PRs
    // (the other read of the config at the default branch is the owner view's).
    assert!(
        config_reads
            .iter()
            .all(|q| !q.contains("base1111") && !q.contains("base2222")),
        "{config_reads:?}"
    );
    assert_eq!(config_reads.len(), 2, "{config_reads:?}");
}
