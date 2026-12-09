//! `bosun digest` shows the owner rows of `bosun inbox` and makes no board read of its own (F4).
mod common;

use common::fake::{FakeGithub, Logged};
use common::run_env;
use serde_json::{Value, json};

const NOW: &str = "2026-11-12T06:00:00Z";
const WAITING: &str = "high risk, owner approval needed: R-gov, R-ci";
const ENV: &[(&str, &str)] = &[
    ("BOSUN_OWNER_TOKEN", "canary-owner-token-f4"),
    ("BOSUN_HTTP_MAX_SLEEP_MS", "0"),
];

fn sha(n: u64) -> String {
    format!("{n:040x}")
}

fn open_pr(fake: &FakeGithub, n: u64, title: &str) {
    fake.pull(n, title, &format!("b{n}"), "");
    fake.pull_as_issue(n, title);
    let h = json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")});
    fake.pull_set(n, "head", h);
    fake.status(&sha(n), "risk-check", "failure", WAITING);
    fake.compare_file("base0000", &sha(n), &format!("governance/f{n}.toml"), "@@");
}

/// PR `n`, ready for an owner.
fn ready(fake: &FakeGithub, n: u64, title: &str) {
    open_pr(fake, n, title);
    fake.status(&sha(n), "review-verdict", "success", "approved");
    fake.check_run(&sha(n), "ci-ok", "completed", Some("success"));
}

/// Two owner PRs, one PR that waits on the reviewer, one open ask: three owner rows.
fn board() -> FakeGithub {
    let fake = FakeGithub::start();
    ready(&fake, 15, "second change");
    ready(&fake, 12, "first change");
    open_pr(&fake, 17, "needs review");
    fake.issue(30, "which db?", &["bosun:state/needs-human"], "body");
    fake
}

fn ok(fake: &FakeGithub, args: &[&str]) -> Value {
    let (code, v) = run_env(fake, "session_orch", NOW, args, ENV);
    assert_eq!(code, 0, "{v}");
    v
}

fn gets(log: &[Logged]) -> Vec<String> {
    let mut g: Vec<String> = (log.iter())
        .filter(|r| r.method == "GET")
        .map(|r| format!("{}?{}", r.path, r.query))
        .collect();
    g.sort();
    g
}

/// The reads only the digest's summary and budget sections make: the merged PRs (updated-since
/// listing), the releases, and the default branch's `.bosun` config files.
fn summary_read(r: &str) -> bool {
    (r.contains("/pulls?") && r.contains("sort=updated"))
        || r.contains("/releases")
        || r.contains("/contents/.bosun/")
}

#[test]
fn the_digest_has_one_line_per_owner_row_of_the_inbox_in_order() {
    let fake = board();
    let inbox = ok(&fake, &["inbox", "--for", "owner", "--md"]);
    let rows = inbox["data"]["rows"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 3, "{inbox}");
    assert!(rows.iter().all(|r| r["who"] == "owner"), "{inbox}");
    let md = inbox["data"]["md"].as_str().unwrap();
    let v = ok(&fake, &["digest"]);
    let d = &v["data"];
    let message = d["message"].as_str().unwrap();
    // The table as inbox renders it, whole and in order: one line per owner row.
    assert!(message.contains(md), "{message}\n---\n{md}");
    let mut at = 0;
    for r in &rows {
        let todo = r["do"].as_str().unwrap();
        let line = (message.lines())
            .find(|l| l.starts_with("| owner |") && l.contains(&todo.replace('|', "\\|")))
            .unwrap_or_else(|| panic!("no line for {r}\n{message}"));
        let pos = message.find(line).unwrap();
        assert!(pos >= at, "out of inbox order: {line}");
        at = pos;
    }
    assert_eq!(d["inbox"], json!(rows));
    // The reviewer's PR is not the owner's.
    assert!(!message.contains("| reviewer |"), "{message}");
    // The digest's own sections still come from the same read.
    assert_eq!(d["items"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(
        d["asks"],
        json!([{"issue": 30, "answer": "bosun answer 30 --chat"}])
    );
}

#[test]
fn with_no_owner_row_the_section_is_absent() {
    let fake = FakeGithub::start();
    let inbox = ok(&fake, &["inbox", "--for", "owner"]);
    assert_eq!(inbox["data"]["rows"], json!([]), "{inbox}");
    let v = ok(&fake, &["digest"]);
    let message = v["data"]["message"].as_str().unwrap();
    assert!(!message.contains("| who |"), "{message}");
    assert!(!message.contains("Waiting on the owner"), "{message}");
    assert!(v["data"].get("inbox").is_none(), "{v}");
}

#[test]
fn the_digest_makes_no_board_read_of_its_own() {
    let fake = board();
    ok(&fake, &["inbox"]);
    let inbox = gets(&fake.requests());
    let fake = board();
    ok(&fake, &["digest"]);
    let digest = gets(&fake.requests());
    // Every inbox read, once each; what is left is the summary's and the budget's.
    let mut extra = digest.clone();
    for r in &inbox {
        let i = (extra.iter().position(|x| x == r))
            .unwrap_or_else(|| panic!("the digest misses the inbox read {r}\n{digest:#?}"));
        extra.remove(i);
    }
    assert!(!extra.is_empty(), "{digest:#?}");
    assert!(
        extra.iter().all(|r| summary_read(r)),
        "reads of the digest's own: {extra:#?}"
    );
    assert_eq!(digest.len(), inbox.len() + extra.len());
}
