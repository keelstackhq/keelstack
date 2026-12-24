//! `bosun review-loop <pr> [--max N]` and `--report`: rounds from verdict comments, one next step.

mod common;

use bosun::core::verdict::{Finding, Verdict, comment_body};
use common::fake::FakeGithub;
use common::run;
use serde_json::Value;

const NOW: &str = "2026-11-18T10:00:00Z";

fn verdict(head: &str, kind: &str, conf: f64, escalate: bool, pr: u64) -> Verdict {
    Verdict {
        pr,
        head_sha: head.into(),
        verdict: kind.into(),
        confidence: conf,
        findings: if kind == "approve" {
            vec![]
        } else {
            vec![Finding {
                severity: "major".into(),
                file: "src/a.rs".into(),
                line: Some(3),
                claim: "wrong".into(),
                evidence: "see line".into(),
            }]
        },
        lessons_hit: vec![],
        escalate_risk: escalate,
        chunks_reviewed: vec![],
    }
}

fn post(fake: &FakeGithub, user: &str, v: &Verdict) {
    post_as(fake, user, "session_rev", v);
}

fn post_as(fake: &FakeGithub, user: &str, session: &str, v: &Verdict) {
    fake.comment_by(v.pr, user, &comment_body(v, session, None));
}

fn fake() -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull_as_issue(1, "change");
    fake.pull(1, "change", "feature", "Closes #7");
    fake
}

fn lp(fake: &FakeGithub, args: &[&str]) -> (i32, Value) {
    let mut a = vec!["review-loop"];
    a.extend_from_slice(args);
    run(fake, "session_test", NOW, &a)
}

#[test]
fn no_verdict_spawns_a_reviewer_with_the_posting_text() {
    let f = fake();
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "spawn-reviewer");
    assert_eq!(v["data"]["rounds"], 0);
    assert_eq!(v["data"]["max"], 5);
    let prompt = v["next"][0]["args"]["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("bosun verdict comment --from -"),
        "{prompt}"
    );
    assert!(prompt.contains("scratchpad"), "{prompt}");
}

#[test]
fn clean_verdict_at_head_is_ready() {
    let f = fake();
    post(&f, "ada", &verdict("sha1", "approve", 0.95, false, 1));
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "ready");
    assert_eq!(v["data"]["rounds"], 1);
}

#[test]
fn request_changes_gives_findings_to_fix() {
    let f = fake();
    post(
        &f,
        "ada",
        &verdict("sha1", "request-changes", 0.9, false, 1),
    );
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "fix");
    assert_eq!(v["data"]["findings"][0]["file"], "src/a.rs");
    assert!(
        v["next"][0]["args"]["prompt"]
            .as_str()
            .unwrap()
            .contains("src/a.rs")
    );
}

#[test]
fn escalated_verdict_asks_the_owner() {
    let f = fake();
    post(&f, "ada", &verdict("sha1", "approve", 0.95, true, 1));
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["step"], "ask-owner");
}

#[test]
fn stale_verdict_spawns_a_new_round_until_the_limit() {
    let f = fake();
    post(
        &f,
        "ada",
        &verdict("old1", "request-changes", 0.9, false, 1),
    );
    post(
        &f,
        "ada",
        &verdict("old2", "request-changes", 0.9, false, 1),
    );
    let (code, v) = lp(&f, &["1", "--max", "3"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "spawn-reviewer");
    assert_eq!(v["data"]["rounds"], 2);
    let (code, v) = lp(&f, &["1", "--max", "2"]);
    assert_eq!(code, 5, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("round 3"));
}

#[test]
fn bot_verdict_is_never_ready() {
    let f = fake();
    post(
        &f,
        "github-actions[bot]",
        &verdict("sha1", "approve", 0.95, false, 1),
    );
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "spawn-reviewer");
    assert_eq!(v["data"]["rounds"], 0);
}

#[test]
fn report_lists_open_prs_that_need_attention() {
    let f = fake();
    f.pull_as_issue(2, "other");
    f.pull(2, "other", "feature2", "");
    f.pull_as_issue(3, "done");
    f.pull(3, "done", "feature3", "");
    post(&f, "ada", &verdict("sha3", "approve", 0.95, false, 3));
    post(&f, "ada", &verdict("old", "request-changes", 0.9, false, 2));
    let (code, v) = lp(&f, &["--report"]);
    assert_eq!(code, 0, "{v}");
    let rows = v["data"]["prs"].as_array().unwrap();
    let step = |n: u64| {
        rows.iter()
            .find(|r| r["pr"] == n)
            .map(|r| r["step"].clone())
    };
    assert_eq!(step(1), Some("spawn-reviewer".into()));
    assert_eq!(step(2), Some("spawn-reviewer".into()));
    assert_eq!(step(3), None, "ready PRs are not listed");
    assert_eq!(rows.iter().find(|r| r["pr"] == 2).unwrap()["rounds"], 1);
}

#[test]
fn newer_comment_of_the_same_session_replaces_and_outsiders_do_not_count() {
    let f = fake();
    post(
        &f,
        "ada",
        &verdict("sha1", "request-changes", 0.9, false, 1),
    );
    post(&f, "ada", &verdict("sha1", "approve", 0.95, false, 1));
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["data"]["step"], "ready", "{v}");
    let g = fake();
    g.permission("eve", "read");
    post(&g, "eve", &verdict("sha1", "approve", 0.95, false, 1));
    let (_, v) = lp(&g, &["1"]);
    assert_eq!(v["data"]["step"], "spawn-reviewer", "{v}");
}

#[test]
fn low_confidence_approve_is_fix_with_reasons() {
    let f = fake();
    post(&f, "ada", &verdict("sha1", "approve", 0.6, false, 1));
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["data"]["step"], "fix");
    assert!(
        v["data"]["reasons"][0]
            .as_str()
            .unwrap()
            .contains("confidence")
    );
}

#[test]
fn edited_and_foreign_pr_comments_do_not_count() {
    let f = fake();
    f.comment_edited(
        1,
        "ada",
        &comment_body(&verdict("sha1", "approve", 0.95, false, 1), "s", None),
    );
    f.comment_by(
        1,
        "ada",
        &comment_body(&verdict("sha1", "approve", 0.95, false, 2), "s", None),
    );
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["data"]["step"], "spawn-reviewer", "{v}");
    assert_eq!(v["data"]["rounds"], 0);
}

#[test]
fn limit_comes_from_the_default_branch_and_max_only_lowers_it() {
    let f = fake();
    f.content(
        ".bosun/bosun.toml",
        "refs/heads/main",
        "[mode]\nreview_rounds = 2\n",
    );
    post(
        &f,
        "ada",
        &verdict("old1", "request-changes", 0.9, false, 1),
    );
    post(
        &f,
        "ada",
        &verdict("old2", "request-changes", 0.9, false, 1),
    );
    let (code, v) = lp(&f, &["1", "--max", "9"]);
    assert_eq!(code, 5, "{v}");
    assert_eq!(v["data"]["max"], 2);
}

#[test]
fn request_changes_at_round_max_asks_the_owner() {
    let f = fake();
    post(
        &f,
        "ada",
        &verdict("sha1", "request-changes", 0.9, false, 1),
    );
    let (code, v) = lp(&f, &["1", "--max", "1"]);
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("round limit")
    );
}

#[test]
fn another_sessions_request_changes_beats_an_approve() {
    let f = fake();
    post_as(&f, "ada", "s1", &verdict("sha1", "approve", 0.95, false, 1));
    post_as(
        &f,
        "bob",
        "s2",
        &verdict("sha1", "request-changes", 0.9, false, 1),
    );
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["data"]["step"], "fix", "{v}");
}

#[test]
fn bot_escalation_is_ignored() {
    let f = fake();
    f.content(
        ".bosun/bosun.toml",
        "main",
        "[approvals]\nverdict_bots = [\"review-bot[bot]\"]\n",
    );
    post(
        &f,
        "review-bot[bot]",
        &verdict("sha1", "approve", 0.95, true, 1),
    );
    let (code, v) = lp(&f, &["1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["step"], "spawn-reviewer");
}

const UNATTENDED: &str = "[approvals]\npolicy = \"unattended\"\n\n[review]\nverdicts_needed = 1\nblock_on = \"blocker\"\n";

/// PR 1 closes issue 7, leased by `author`, under `config` at its base and on main.
fn unattended(config: &str) -> FakeGithub {
    let f = fake();
    f.issue(7, "task", &[], "Do it.");
    f.comment(
        7,
        &common::lease_note("author", "2026-11-18T12:00:00Z", "src/**"),
    );
    for at in ["base0000", "refs/heads/main"] {
        f.content(".bosun/bosun.toml", at, config);
    }
    f
}

fn approve(f: &FakeGithub, session: &str, confidence: f64) {
    let v = verdict("sha1", "approve", confidence, false, 1);
    post_as(f, "ada", session, &v);
}

#[test]
fn unattended_is_ready_only_with_a_clean_independent_verdict() {
    for (session, confidence) in [("rev", 0.87), ("author", 0.95), ("author/r1", 0.95)] {
        let f = unattended(UNATTENDED);
        approve(&f, session, confidence);
        let (code, v) = lp(&f, &["1"]);
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["data"]["step"], "spawn-reviewer", "{session}: {v}");
        let why = v["data"]["reasons"][0].as_str().unwrap();
        assert!(why.contains("0/1 independent clean verdicts"), "{why}");
        assert_eq!(v["next"][0]["tool"], "create_session");
        let prompt = v["next"][0]["args"]["prompt"].as_str().unwrap();
        assert!(prompt.contains("does not count"), "{prompt}");
        assert!(prompt.contains("bosun verdict comment"), "{prompt}");
        assert!(!v["data"]["reason"].as_str().unwrap().contains("review.yml"));
        // The report uses the same rule.
        let (_, r) = lp(&f, &["--report"]);
        assert_eq!(r["data"]["prs"][0]["step"], "spawn-reviewer", "{r}");
        approve(&f, "rev2", 0.95);
        let (_, v) = lp(&f, &["1"]);
        assert_eq!(v["data"]["step"], "ready", "{v}");
        assert_eq!(
            lp(&f, &["--report"]).1["data"]["prs"],
            serde_json::json!([])
        );
    }
    // The first review is asked for in its own session too; other policies ask as before.
    let (_, v) = lp(&unattended(UNATTENDED), &["1"]);
    assert_eq!(v["next"][0]["tool"], "create_session", "{v}");
    let f = unattended(&UNATTENDED.replace("\"unattended\"", "\"quorum\""));
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["next"][0]["tool"], "Agent", "{v}");
    assert_eq!(v["data"]["reason"], Value::Null);
    approve(&f, "author", 0.87);
    assert_eq!(lp(&f, &["1"]).1["data"]["step"], "ready");
}

#[test]
fn unattended_reviews_of_one_head_that_do_not_count_reach_the_limit() {
    let f = unattended(UNATTENDED);
    for n in 1..=3 {
        // The same session again: its newest verdict replaces the older one, the round counts.
        approve(&f, "author", 0.95);
        let (code, v) = lp(&f, &["1", "--max", "3"]);
        assert_eq!(v["data"]["rounds"], n, "{v}");
        assert_eq!(code, if n < 3 { 0 } else { 5 }, "{v}");
    }
}

#[test]
fn unattended_ci_mode_names_the_workflow_only_without_a_ci_record() {
    let f = unattended(&format!("{UNATTENDED}mode = \"ci\"\n"));
    let (_, v) = lp(&f, &["1"]);
    let why = v["data"]["reason"].as_str().unwrap();
    assert!(why.contains(".github/workflows/review.yml"), "{why}");
    // The agent gets the review itself, with or without a tool that starts sessions.
    assert!(why.contains("wait for no person"), "{why}");
    assert!(why.contains("Without a create_session tool"), "{why}");
    let ci = |approved: bool, confidence: f64| {
        let line = format!(
            "Review verdict: x.\n\n{{\"bosun\":\"verdict\",\"session\":\"review-ci\",\"head_sha\":\"sha1\",\"approved\":{approved},\"confidence\":{confidence},\"major\":0}}"
        );
        f.comment_by(1, "github-actions[bot]", &line);
        lp(&f, &["1"]).1["data"].clone()
    };
    let d = ci(true, 0.87);
    assert_eq!(d["step"], "spawn-reviewer", "{d}");
    assert!(!d["reason"].as_str().unwrap().contains("review.yml"), "{d}");
    let d = ci(true, 0.95);
    assert_eq!(d["step"], "ready", "{d}");
    let d = ci(false, 0.95);
    assert_eq!(d["step"], "fix", "{d}");
}

#[test]
fn unattended_a_bot_verdict_that_blocks_the_gate_is_not_ready() {
    let f = unattended(&UNATTENDED.replace(
        "policy = \"unattended\"",
        "policy = \"unattended\"\nverdict_bots = [\"review-bot[bot]\"]",
    ));
    f.permission("review-bot[bot]", "read");
    approve(&f, "rev", 0.95);
    let v = verdict("sha1", "request-changes", 0.9, false, 1);
    post(&f, "review-bot[bot]", &v);
    f.last_comment(|c| c.user_type = Some("Bot".into()));
    let (_, v) = lp(&f, &["1"]);
    assert_eq!(v["data"]["step"], "fix", "{v}");
    assert!(
        v["data"]["reasons"][0]
            .as_str()
            .unwrap()
            .contains("review-bot"),
        "{v}"
    );
}
