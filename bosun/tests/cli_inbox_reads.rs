//! `bosun inbox` reads the board once and keeps its reason (F2: R2-01, R2-02, R2-03).
mod common;

use common::fake::{FakeGithub, Logged};
use common::{run, run_env};
use serde_json::{Value, json};

const T0: &str = "2026-10-22T10:00:00Z";
const WAITING: &str = "high risk, owner approval needed: R-gov";
const RISK: &str = ".github/workflows/risk.yml";

fn sha(n: u64) -> String {
    format!("{n:040x}")
}

fn open_pr(fake: &FakeGithub, n: u64, title: &str) {
    fake.pull(n, title, &format!("b{n}"), "");
    fake.pull_as_issue(n, title);
    fake.pull_set(
        n,
        "head",
        json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")}),
    );
}

fn waiting(fake: &FakeGithub, n: u64, title: &str) {
    open_pr(fake, n, title);
    fake.status(&sha(n), "risk-check", "failure", WAITING);
    fake.compare_file("base0000", &sha(n), &format!("governance/f{n}.toml"), "@@");
}

fn ready(fake: &FakeGithub, n: u64, title: &str) {
    waiting(fake, n, title);
    fake.status(&sha(n), "review-verdict", "success", "approved");
    fake.check_run(&sha(n), "ci-ok", "completed", Some("success"));
}

/// Open PR `n` with no status on its head whose risk workflow ended with `startup_failure`.
fn never_started(fake: &FakeGithub, n: u64) {
    open_pr(fake, n, "risky");
    fake.state.lock().unwrap().runs.push(json!({
        "id": 1000 + n, "head_sha": sha(n), "name": "risk", "path": RISK,
        "event": "pull_request_target", "status": "completed", "conclusion": "startup_failure",
        "pull_requests": [], "html_url": format!("https://github.test/acme/widget/actions/runs/{}", 1000 + n)
    }));
}

fn five(fake: &FakeGithub) {
    ready(fake, 1, "One");
    ready(fake, 2, "Two");
    waiting(fake, 3, "Three");
    waiting(fake, 4, "Four");
    fake.status(&sha(4), "review-verdict", "success", "approved");
    waiting(fake, 5, "Five");
}

fn ok(fake: &FakeGithub, args: &[&str]) -> Value {
    let (code, v) = run(fake, "session_a", T0, args);
    assert_eq!(code, 0, "{v}");
    v
}

fn gets(log: &[Logged]) -> Vec<&Logged> {
    log.iter().filter(|r| r.method == "GET").collect()
}

/// A read of the issues (list, comments), which only inbox makes.
fn issue_read(r: &Logged) -> bool {
    r.path.contains("/issues")
}

fn pull_lists(log: &[Logged]) -> usize {
    gets(log)
        .iter()
        // The fake pages at 2 items: one listing is its first page plus `page=N` follow-ups.
        .filter(|r| r.path.ends_with("/pulls") && r.query.contains("state=open"))
        .filter(|r| !r.query.contains("&page=") || r.query.ends_with("&page=1"))
        .count()
}

fn rows(v: &Value) -> Vec<Value> {
    v["data"]["rows"].as_array().unwrap().clone()
}

#[test]
fn inbox_makes_no_read_the_board_already_made() {
    let fake = FakeGithub::start();
    five(&fake);
    // With the owner token: a tokenless listing reads without auth, which the fake refuses.
    let (code, l) = run_env(
        &fake,
        "session_a",
        T0,
        &["approve", "--list"],
        &[("BOSUN_OWNER_TOKEN", "owner-token-f2")],
    );
    assert_eq!(code, 0, "{l}");
    assert_eq!(l["data"]["ready"].as_array().map_or(0, Vec::len), 2, "{l}");
    let list = fake.requests();
    let v = ok(&fake, &["inbox"]);
    let all = fake.requests();
    let inbox = &all[list.len()..];
    let board = |log: &[Logged]| gets(log).into_iter().filter(|r| !issue_read(r)).count();
    let pr_reads = |log: &[Logged]| {
        let mut p: Vec<String> = gets(log)
            .into_iter()
            .filter(|r| !issue_read(r) && !r.path.contains("/actions/runs"))
            .map(|r| format!("{}?{}", r.path, r.query))
            .collect();
        p.sort();
        p
    };
    // Every PR read inbox makes, approve --list makes too: nothing is read twice.
    let (mine, theirs) = (pr_reads(inbox), pr_reads(&list));
    assert!(
        mine.iter().all(|r| theirs.contains(r)),
        "inbox {mine:#?}\nlist {theirs:#?}"
    );
    assert!(
        mine.len() <= theirs.len(),
        "inbox {mine:#?}\nlist {theirs:#?}"
    );
    // The release run list is the one non-issue read inbox adds.
    assert!(
        board(inbox) <= board(&list) + 1,
        "{} > {} + 1",
        board(inbox),
        board(&list)
    );
    // The rest are the issue reads: one paged list of the open issues.
    let issues = gets(inbox).into_iter().filter(|r| issue_read(r)).count();
    assert!(issues <= 3, "{:#?}", gets(inbox));
    let rs = rows(&v);
    for n in 1..=5 {
        assert!(rs.iter().any(|r| r["ref"] == format!("#{n}")), "#{n}: {v}");
    }
}

#[test]
fn inbox_lists_the_open_prs_exactly_once() {
    let fake = FakeGithub::start();
    five(&fake);
    let v = ok(&fake, &["inbox"]);
    assert_eq!(pull_lists(&fake.requests()), 1, "{:#?}", fake.requests());
    let owner = rows(&v).into_iter().filter(|r| r["who"] == "owner").count();
    assert_eq!(owner, 2, "{v}");
}

#[test]
fn a_gate_workflow_that_never_started_is_an_owner_row_with_its_reason() {
    let fake = FakeGithub::start();
    never_started(&fake, 6);
    let v = ok(&fake, &["inbox"]);
    let rs = rows(&v);
    let r = rs.iter().find(|r| r["ref"] == "#6").expect("row for #6");
    assert_eq!(r["who"], "owner", "{r}");
    let why = r["why"].as_str().unwrap();
    assert!(why.contains("`startup_failure`"), "{why}");
    assert!(why.contains("Settings > Actions"), "{why}");
    assert!(!r["do"].as_str().unwrap().contains("/bosun approve"), "{r}");
}

#[test]
fn status_counts_the_waiting_prs_inbox_shows() {
    let fake = FakeGithub::start();
    five(&fake);
    never_started(&fake, 6);
    let v = ok(&fake, &["inbox"]);
    let shown = rows(&v)
        .iter()
        .filter(|r| {
            r["ref"].as_str().unwrap().starts_with('#')
                && r["what"].as_str().unwrap().starts_with("PR #")
        })
        .filter(|r| !r["why"].as_str().unwrap().starts_with("approval wanted"))
        .count();
    assert_eq!(shown, 4, "{v}");
    let s = ok(&fake, &["status"]);
    assert_eq!(s["data"]["prs"]["waiting"], 4, "{s}");
    assert_eq!(s["data"]["prs"]["ready"], 2, "{s}");
}
