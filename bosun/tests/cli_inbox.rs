mod common;

use common::fake::FakeGithub;
use common::run;
use serde_json::{Value, json};

const T0: &str = "2026-10-22T10:00:00Z";
const WAITING: &str = "high risk, owner approval needed: R-gov";

fn sha(n: u64) -> String {
    format!("{n:040x}")
}

fn waiting(fake: &FakeGithub, n: u64, title: &str) {
    fake.pull(n, title, &format!("b{n}"), "");
    fake.pull_as_issue(n, title);
    fake.pull_set(
        n,
        "head",
        json!({"sha": sha(n), "ref": format!("b{n}"), "label": format!("acme:b{n}")}),
    );
    fake.status(&sha(n), "risk-check", "failure", WAITING);
    fake.compare_file("base0000", &sha(n), &format!("governance/f{n}.toml"), "@@");
}

fn ready(fake: &FakeGithub, n: u64, title: &str) {
    waiting(fake, n, title);
    fake.status(&sha(n), "review-verdict", "success", "approved");
    fake.check_run(&sha(n), "ci-ok", "completed", Some("success"));
}

fn inbox(fake: &FakeGithub, extra: &[&str]) -> Value {
    let mut args = vec!["inbox"];
    args.extend(extra);
    let (code, v) = run(fake, "session_a", T0, &args);
    assert_eq!(code, 0, "{v}");
    v
}

fn rows(v: &Value) -> Vec<Value> {
    v["data"]["rows"].as_array().unwrap().clone()
}

#[test]
fn a_ready_pr_is_an_owner_row_with_the_full_sha() {
    let fake = FakeGithub::start();
    ready(&fake, 7, "Ship it");
    let rs = rows(&inbox(&fake, &[]));
    let r = rs.iter().find(|r| r["ref"] == "#7").expect("row for #7");
    assert_eq!(r["who"], "owner");
    let todo = r["do"].as_str().unwrap();
    assert!(todo.contains("/bosun approve"), "{todo}");
    assert!(todo.contains(&sha(7)) && sha(7).len() == 40, "{todo}");
}

#[test]
fn a_waiting_pr_is_a_ci_or_reviewer_row_without_an_approve_command() {
    let fake = FakeGithub::start();
    waiting(&fake, 8, "Not yet");
    fake.status(&sha(8), "review-verdict", "success", "approved");
    waiting(&fake, 9, "Needs review");
    let rs = rows(&inbox(&fake, &[]));
    let ci = rs.iter().find(|r| r["ref"] == "#8").expect("row for #8");
    assert_eq!(ci["who"], "ci");
    let rv = rs.iter().find(|r| r["ref"] == "#9").expect("row for #9");
    assert_eq!(rv["who"], "reviewer");
    for r in [ci, rv] {
        assert!(!r["do"].as_str().unwrap().contains("/bosun approve"), "{r}");
    }
}

#[test]
fn a_waiting_release_run_is_an_owner_row_and_an_unreadable_wait_says_unknown() {
    let fake = FakeGithub::start();
    // The fake lists runs with no `head_sha` filter under the empty sha.
    let id = fake.workflow_file_run(
        "",
        ".github/workflows/release.yml",
        "workflow_dispatch",
        "waiting",
        None,
    );
    let rs = rows(&inbox(&fake, &[]));
    let r = rs
        .iter()
        .find(|r| r["what"].as_str().unwrap().contains("release"))
        .expect("a release row, not dropped");
    assert_eq!(r["who"], "owner");
    assert!(
        r["do"].as_str().unwrap().contains(&format!(
            "https://github.test/acme/widget/actions/runs/{id}"
        )),
        "{r}"
    );
    // The fake has no pending_deployments route: the read fails.
    assert_eq!(r["why"], "unknown");
}

#[test]
fn text_from_github_is_neutralised() {
    let fake = FakeGithub::start();
    ready(&fake, 5, "**bold** [x](http://e.test) @octocat `tick`");
    let v = inbox(&fake, &[]);
    let rs = rows(&v);
    let r = rs.iter().find(|r| r["ref"] == "#5").unwrap();
    let what = r["what"].as_str().unwrap();
    assert_eq!(what, "PR #5 `**bold** [x](http://e.test) @octocat ˋtickˋ`");
}

#[test]
fn md_prints_one_line_per_row() {
    let fake = FakeGithub::start();
    ready(&fake, 1, "One");
    ready(&fake, 2, "Two");
    let v = inbox(&fake, &["--md"]);
    let n = rows(&v).len();
    assert!(n >= 2);
    let md = v["data"]["md"].as_str().unwrap();
    // A header and its rule, then one line per row.
    assert_eq!(md.lines().count(), n + 2, "{md}");
    assert!(md.lines().all(|l| l.starts_with('|')), "{md}");
}

#[test]
fn inbox_sends_no_write_call_and_for_filters() {
    let fake = FakeGithub::start();
    ready(&fake, 3, "Three");
    fake.issue(40, "stuck", &["bosun:state/needs-human"], "");
    let v = inbox(&fake, &["--for", "owner"]);
    assert!(rows(&v).iter().all(|r| r["who"] == "owner"));
    let v = inbox(&fake, &["--for", "agent"]);
    assert!(rows(&v).iter().all(|r| r["who"] != "owner"));
    let writes: Vec<_> = fake
        .requests()
        .into_iter()
        .filter(|r| r.method != "GET")
        .collect();
    assert!(writes.is_empty(), "{writes:?}");
}

#[test]
fn a_lease_of_this_session_is_a_resume_row() {
    let fake = FakeGithub::start();
    fake.issue(12, "task", &["bosun:state/building"], "");
    fake.comment(
        12,
        &common::lease_note("session_a", "2026-10-22T10:20:00Z", "src/**"),
    );
    let rs = rows(&inbox(&fake, &[]));
    let r = rs.iter().find(|r| r["ref"] == "#12").expect("resume row");
    assert_eq!(r["who"], "agent");
    assert_eq!(r["do"], "bosun resume");
}

#[test]
fn a_skipped_pr_gets_no_reread_row() {
    let fake = FakeGithub::start();
    ready(&fake, 7, "Unreadable files");
    // The board cannot read the files of #7 and skips it; its statuses still say ready.
    fake.fail_path(&format!("...{}", sha(7)), 500);
    let v = inbox(&fake, &[]);
    assert!(
        v["data"]["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["pr"] == 7),
        "{v}"
    );
    assert!(rows(&v).iter().all(|r| r["ref"] != "#7"), "{v}");
}

#[test]
fn an_unreadable_run_list_keeps_an_owner_row_saying_unknown() {
    let fake = FakeGithub::start();
    fake.fail_path("/actions/runs", 500);
    let rs = rows(&inbox(&fake, &[]));
    let r = rs.iter().find(|r| r["ref"] == "release").expect("a row");
    assert_eq!(r["who"], "owner");
    assert_eq!(r["why"], "unknown");
}
