//! `bosun wait` output and its schema agree (R2-06), and `--full` keeps the full map (R2-08).

mod common;

use common::fake::FakeGithub;
use common::schema_check::check;
use common::{bosun, one_object};
use serde_json::{Value, json};

/// `bosun wait ...` with a 20 ms poll base; returns (exit code, envelope).
fn wait(fake: &FakeGithub, args: &[&str]) -> (i32, Value) {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_WAIT_BASE_MS", "20")
        .arg("wait")
        .args(args)
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

fn wait_schema() -> bosun::schema::Ty {
    bosun::schema::parse(bosun::schema::data_of("wait").expect("a wait schema")).unwrap()
}

/// A `wait` data object with these `before` and `after` snapshots.
fn data(before: Value, after: Value) -> Value {
    json!({"changed": false, "polls": 1, "before": before, "after": after,
        "heartbeat": {"beats": 0, "error": null, "leases": [], "left": [], "reaped": [],
        "registry": false}})
}

#[test]
fn the_schema_names_the_short_form_on_after_not_on_before() {
    let t = wait_schema();
    let short = json!({"ok": 1, "failing": ["b"], "pending": []});
    let full = json!({"a": "success", "c": null});
    // What `--once` prints: no checks before, the short form after.
    let once = data(
        json!({"state": "open"}),
        json!({"state": "open", "checks": short}),
    );
    check(&t, &once, "data").unwrap();
    // `--full` and a timed wait: the map (or "no checks yet") on both.
    check(
        &t,
        &data(json!({"checks": full}), json!({"checks": full})),
        "data",
    )
    .unwrap();
    let none = json!({"checks": "no checks yet"});
    check(&t, &data(none.clone(), none), "data").unwrap();
    // The short form is never printed on `before`.
    let e = check(&t, &data(json!({"checks": short}), json!({})), "data");
    assert!(e.is_err(), "before.checks accepts the short form");
    // `after.checks` is typed, not any value.
    let e = check(&t, &data(json!({}), json!({"checks": 5})), "data");
    assert!(e.is_err(), "after.checks accepts an int");
}

#[test]
fn once_full_equals_the_full_map_on_both_sides() {
    let fake = FakeGithub::start();
    fake.pull(5, "Work", "claude/work", "");
    for i in 0..26 {
        fake.check_run(
            "sha5",
            &format!("check-{i:02}"),
            "completed",
            Some("success"),
        );
    }
    let (code, f) = wait(&fake, &["--pr", "5", "--once", "--full"]);
    assert_eq!(code, 0, "{f}");
    assert_eq!(f["data"]["before"], f["data"]["after"], "{f}");
    let checks = f["data"]["after"]["checks"].as_object().unwrap();
    assert_eq!(checks.len(), 26, "{f}");
    assert_eq!(checks["check-07"], "success");
}

#[test]
fn a_pr_with_no_checks_yet_says_so_with_full_and_with_once() {
    let fake = FakeGithub::start();
    fake.pull(5, "Work", "claude/work", "");
    let (code, v) = wait(&fake, &["--pr", "5", "--timeout", "0", "--full"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["before"]["checks"], "no checks yet", "{v}");
    assert_eq!(v["data"]["after"]["checks"], "no checks yet", "{v}");
    assert_eq!(v["data"]["before"], v["data"]["after"], "{v}");

    let (code, v) = wait(&fake, &["--pr", "5", "--once"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["after"]["checks"], "no checks yet", "{v}");
}
