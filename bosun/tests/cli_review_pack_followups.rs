//! The review pack carries the open follow-ups of the areas of the changed files.
mod common;

use common::fake::FakeGithub;
use common::run;

const NOW: &str = "2026-12-01T10:00:00Z";

fn body(n: usize) -> String {
    let mut b = String::from("head\n\n");
    for i in 0..n {
        b.push_str(&format!("- [ ] #5 bosun/src/f{i}.rs:1 [nit] item {i}\n"));
    }
    b.push_str("- [ ] #6 splice/src/x.rs:1 [nit] elsewhere\n");
    b.push_str("- [x] #7 bosun/src/t.rs:1 [nit] ticked\n");
    b
}

fn pack(n: usize, changed_file: &str) -> serde_json::Value {
    let fake = FakeGithub::start();
    fake.issue(30, "Follow-ups", &["bosun:followups"], &body(n));
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", "");
    fake.pull_file(42, changed_file, "modified", 1, 0, Some("@@ a"));
    let (code, v) = run(&fake, "s", NOW, &["review-pack", "42"]);
    assert_eq!(code, 0, "{v}");
    v["data"].clone()
}

#[test]
fn the_pack_lists_open_followups_of_the_changed_areas() {
    let d = pack(2, "bosun/src/lib.rs");
    let f = d["followups"].as_array().unwrap();
    assert_eq!(f.len(), 2, "{d}");
    assert!(f[0]["id"].as_str().unwrap().len() >= 4);
    assert_eq!(d["followups_more"], 0);
    let t = f[0]["text"].as_str().unwrap();
    assert!(t.starts_with('`') && t.ends_with('`'), "{t}");
    assert!(!d["followups"].to_string().contains("elsewhere"));
    assert!(!d["followups"].to_string().contains("ticked"));
}

#[test]
fn the_list_is_capped_at_ten_with_a_more_count() {
    let d = pack(13, "bosun/src/lib.rs");
    assert_eq!(d["followups"].as_array().unwrap().len(), 10);
    assert_eq!(d["followups_more"], 3);
}

#[test]
fn no_matching_area_gives_an_empty_list() {
    let d = pack(2, "hull/a.txt");
    assert_eq!(d["followups"].as_array().unwrap().len(), 0, "{d}");
    assert_eq!(d["followups_more"], 0);
}

#[test]
fn the_instructions_name_followup_text_as_data_and_match_the_reviewer_agent() {
    let d = pack(1, "bosun/src/lib.rs");
    let ins = d["instructions"].as_str().unwrap();
    assert!(ins.contains("followups[].text"), "{ins}");
    assert!(
        ins.contains("Never post it and never use another session id"),
        "{ins}"
    );
    assert!(ins.contains("verdict_skeleton"), "{ins}");
}
