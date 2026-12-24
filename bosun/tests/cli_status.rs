mod common;

use common::fake::FakeGithub;
use common::{lease_note, run};
use serde_json::json;

const T0: &str = "2026-10-22T10:00:00Z";

fn join_note(session: &str, expires: &str) -> String {
    format!(
        "{{\"bosun\":\"join\",\"session\":\"{session}\",\"origin\":\"spawned\",\"area\":\"gates\",\"depth\":2,\"expires\":\"{expires}\"}}"
    )
}

fn spend(usd: f64, at: &str) -> String {
    format!("{{\"bosun\":\"spend\",\"session\":\"s\",\"usd\":{usd},\"at\":\"{at}\"}}")
}

#[test]
fn status_on_an_empty_repo() {
    let fake = FakeGithub::start();
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    let d = &v["data"];
    assert_eq!(d["session"], "session_a");
    assert_eq!(d["origin"], "local");
    assert_eq!(d["repo"], "acme/widget");
    assert_eq!(d["halted"], false);
    assert!(d["main_red"].is_null() && d["process_red"].is_null());
    assert_eq!(d["live_sessions"], json!([]));
    assert_eq!(d["leases"], json!([]));
    assert_eq!(d["issues_by_state"], json!({}));
    assert_eq!(d["spend_today_usd"], 0.0);
    assert_eq!(d["budget_pct"], 0.0);
    assert_eq!(d["integrity"], "full");
}

#[test]
fn status_with_a_seeded_repo() {
    let fake = FakeGithub::start();
    fake.variable("BOSUN_HALT", "1");
    fake.issue(1, "bosun registry", &["bosun:registry"], "");
    fake.comment(1, &join_note("session_b", "2026-10-22T10:20:00Z"));
    fake.comment(1, &join_note("session_old", "2026-10-22T09:00:00Z"));
    fake.comment(1, &spend(15.0, "2026-10-22T08:00:00Z"));
    fake.comment_at(
        1,
        "octocat",
        &spend(99.0, "2026-10-21T23:00:00Z"),
        "2026-10-21T23:00:00Z",
    );
    fake.issue(2, "red", &["bosun:main-red"], "");
    fake.issue(3, "proc", &["bosun:process-red"], "");
    fake.issue(10, "t", &["bosun:state/building"], "");
    fake.comment(
        10,
        &lease_note("session_b", "2026-10-22T10:20:00Z", "src/gates/**"),
    );
    fake.issue(11, "t", &["bosun:state/ready"], "");
    fake.issue(12, "t", &["bosun:state/ready"], "");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    let d = &v["data"];
    assert_eq!(d["halted"], true);
    assert_eq!(d["main_red"], 2);
    assert_eq!(d["process_red"], 3);
    assert_eq!(
        d["live_sessions"],
        json!([{"session": "session_b", "origin": "spawned", "area": "gates", "depth": 2,
                "expires": "2026-10-22T10:20:00Z"}])
    );
    assert_eq!(
        d["leases"],
        json!([{"issue": 10, "session": "session_b", "expires": "2026-10-22T10:20:00Z",
                "touch": ["src/gates/**"]}])
    );
    assert_eq!(d["issues_by_state"], json!({"building": 1, "ready": 2}));
    assert_eq!(d["spend_today_usd"], 15.0);
    assert_eq!(d["budget_pct"], 10.0);
}

#[test]
fn budget_pct_uses_the_daily_usd_of_the_default_branch() {
    let (tmp, fake) = (tempfile::tempdir().unwrap(), FakeGithub::start());
    std::fs::create_dir_all(tmp.path().join(".bosun")).unwrap();
    std::fs::write(
        tmp.path().join(".bosun/limits.toml"),
        "[budget]\ndaily_usd = 150\n",
    )
    .unwrap();
    fake.content(".bosun/limits.toml", "main", "[budget]\ndaily_usd = 100\n");
    fake.issue(1, "bosun registry", &["bosun:registry"], "");
    fake.comment(1, &spend(50.0, "2026-10-22T08:00:00Z"));
    let out = common::bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", "session_a")
        .env("BOSUN_NOW", T0)
        .arg("-C")
        .arg(tmp.path())
        .arg("status")
        .output()
        .unwrap();
    let v = common::one_object(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{v}");
    assert_eq!(v["data"]["budget_pct"], 50.0);
    assert_eq!(v["data"]["daily_usd"], 100.0);
}

#[test]
fn a_custom_profile_means_reduced_integrity() {
    let (tmp, fake) = (tempfile::tempdir().unwrap(), FakeGithub::start());
    std::fs::create_dir_all(tmp.path().join(".bosun")).unwrap();
    std::fs::write(
        tmp.path().join(".bosun/bosun.toml"),
        "[[stack]]\npath = \".\"\nprofile = \"mine\"\n",
    )
    .unwrap();
    let (code, v) = run(
        &fake,
        "session_a",
        T0,
        &["-C", tmp.path().to_str().unwrap(), "status"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["integrity"], "reduced");
}

fn open_issue_lists(fake: &FakeGithub) -> usize {
    fake.requests()
        .iter()
        .filter(|r| {
            r.method == "GET" && r.path.ends_with("/issues") && r.query.contains("state=open")
        })
        .count()
}

#[test]
fn status_reads_open_issues_with_at_most_two_list_calls() {
    let fake = FakeGithub::start();
    fake.issue(10, "t", &["bosun:state/building"], "");
    fake.issue(11, "t", &["bosun:state/ready"], "");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["data"]["issues_by_state"],
        json!({"building": 1, "ready": 1})
    );
    assert!(open_issue_lists(&fake) <= 2, "{:?}", fake.requests());
}

#[test]
fn an_issue_with_two_state_labels_counts_once_in_the_first_state() {
    let fake = FakeGithub::start();
    fake.issue(10, "t", &["bosun:state/building", "bosun:state/ready"], "");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["issues_by_state"], json!({"ready": 1}));
}

#[test]
fn pull_requests_in_the_bulk_read_are_not_counted() {
    let fake = FakeGithub::start();
    fake.pull_as_issue(20, "a pull request");
    fake.label(20, "bosun:state/ready");
    fake.label(20, "bosun:process-fix");
    fake.issue(21, "t", &["bosun:state/ready"], "");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["issues_by_state"], json!({"ready": 1}));
    // A ready issue with no age is fresh: it is not stale (the inbox threshold).
    assert_eq!(v["data"]["stale_ready"]["count"], 0);
    assert_eq!(v["data"]["bot_issues"], json!([]));
}

#[test]
fn a_failed_halt_read_still_fails_closed() {
    let fake = FakeGithub::start();
    // The halt read is the first request of `status`.
    fake.fail_next(403, 1);
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["halted"], true);
}

#[test]
fn bot_issues_and_stale_ready_have_counts_and_ages() {
    let fake = FakeGithub::start();
    fake.issue(30, "a", &["bosun:process-fix"], "");
    fake.issue_updated(30, "2026-10-20T10:00:00Z");
    fake.issue(31, "b", &["bosun:process-fix"], "");
    fake.issue_updated(31, "2026-10-21T10:00:00Z");
    fake.issue(32, "c", &["bosun:lesson"], "");
    fake.issue_updated(32, "2026-10-22T04:00:00Z");
    fake.issue(33, "d", &["bosun:state/ready"], "");
    fake.issue_updated(33, "2026-10-12T10:00:00Z");
    fake.issue(34, "e", &["bosun:state/ready"], "");
    fake.issue_updated(34, "2026-10-21T10:00:00Z");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    let d = &v["data"];
    assert_eq!(
        d["bot_issues"],
        json!([
            {"label": "bosun:process-fix", "count": 2, "oldest_days": 2},
            {"label": "bosun:lesson", "count": 1, "oldest_days": 0}
        ])
    );
    assert_eq!(d["stale_ready"], json!({"count": 2, "oldest_days": 10}));
}

#[test]
fn stale_ready_counts_only_ready_issues_at_the_inbox_threshold() {
    let fake = FakeGithub::start();
    fake.issue(40, "old", &["bosun:state/ready"], "");
    fake.issue_updated(40, "2026-10-20T10:00:00Z");
    fake.issue(41, "fresh", &["bosun:state/ready"], "");
    fake.issue_updated(41, "2026-10-22T08:00:00Z");
    let (code, v) = run(&fake, "session_a", T0, &["status"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["issues_by_state"], json!({"ready": 2}));
    assert_eq!(
        v["data"]["stale_ready"],
        json!({"count": 1, "oldest_days": 2})
    );
}

/// A 200 that is not a list is not "no halt issue".
#[test]
fn a_halt_list_that_is_not_a_list_fails_closed() {
    let fake = FakeGithub::start();
    fake.fail_path("/issues", 200);
    let (code, v) = run(&fake, "session_a", T0, &["heartbeat"]);
    assert_eq!(code, 4, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not a list"),
        "{v}"
    );
}
