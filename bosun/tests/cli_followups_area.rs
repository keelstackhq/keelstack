//! `bosun followups list --area` and `bosun followups done` (D-028, S15).
mod common;

use common::fake::FakeGithub;
use common::run;
use serde_json::Value;

const NOW: &str = "2026-12-01T10:00:00Z";

const BODY: &str = "head\n\n- [ ] #5 bosun/src/a.rs:3 [minor] small one\n- [ ] #6 splice/src/b.rs:9 [nit] other area\n- [ ] #7 bosunx/c.rs:1 [nit] sibling prefix\n- [x] #8 bosun/d.rs:1 [nit] ticked\n";

fn setup() -> FakeGithub {
    let fake = FakeGithub::start();
    fake.issue(30, "Follow-ups", &["bosun:followups"], BODY);
    fake
}

fn list(fake: &FakeGithub, extra: &[&str]) -> (i32, Value) {
    let mut a = vec!["followups", "list"];
    a.extend_from_slice(extra);
    run(fake, "s", NOW, &a)
}

fn ids(v: &Value) -> Vec<String> {
    v["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn list_area_keeps_only_items_under_that_folder() {
    let fake = setup();
    let (code, v) = list(&fake, &["--area", "bosun"]);
    assert_eq!(code, 0, "{v}");
    let items = v["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{v}");
    assert_eq!(items[0]["path"], "bosun/src/a.rs");
    assert_eq!(v["data"]["open"], 1);
    let (_, all) = list(&fake, &[]);
    assert_eq!(all["data"]["open"], 3, "{all}");
    let (_, slash) = list(&fake, &["--area", "bosun/"]);
    assert_eq!(ids(&slash), ids(&v));
}

#[test]
fn done_ticks_exactly_one_item_and_is_idempotent() {
    let fake = setup();
    let (_, all) = list(&fake, &[]);
    let id = all["data"]["items"][1]["id"].as_str().unwrap().to_string();
    let (code, v) = run(&fake, "s", NOW, &["followups", "done", &id, "--pr", "40"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["changed"], true);
    assert_eq!(v["data"]["issue"], 30);
    let body = fake.issue_state(30).body;
    assert!(
        body.contains("- [x] #6 splice/src/b.rs:9 [nit] other area"),
        "{body}"
    );
    assert!(
        body.contains("- [ ] #5 bosun/src/a.rs:3 [minor] small one"),
        "{body}"
    );
    assert!(body.contains("- [ ] #7 bosunx/c.rs:1"), "{body}");
    assert!(body.contains("#40"), "{body}");
    let (code, again) = run(&fake, "s", NOW, &["followups", "done", &id, "--pr", "40"]);
    assert_eq!(code, 0, "{again}");
    assert_eq!(again["data"]["changed"], false);
    assert_eq!(fake.issue_state(30).body, body);
}

#[test]
fn an_unknown_id_is_a_usage_error_naming_the_open_ids() {
    let fake = setup();
    let (_, all) = list(&fake, &[]);
    let (code, v) = run(&fake, "s", NOW, &["followups", "done", "zzzz"]);
    assert_eq!(code, 2, "{v}");
    let fix = v["error"]["fix"].as_str().unwrap();
    for id in ids(&all) {
        assert!(fix.contains(&id), "{fix}");
    }
    assert_eq!(fake.issue_state(30).body, BODY);
}

#[test]
fn done_without_a_rolling_issue_is_a_usage_error() {
    let fake = FakeGithub::start();
    let (code, v) = run(&fake, "s", NOW, &["followups", "done", "abcd1234"]);
    assert_eq!(code, 2, "{v}");
}
