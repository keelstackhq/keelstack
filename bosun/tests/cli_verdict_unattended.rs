//! Under the unattended policy (D-033) `review-verdict` goes green only on enough clean verdicts
//! of sessions that did not write the change: it is the only review gate left there.
mod common;

use common::anthropic::FakeAnthropic;
use common::fake::FakeGithub;
use common::{bosun, one_object, run};
use serde_json::{Value, json};

const NOW: &str = "2026-12-05T10:00:00Z";
const BASE: &str = "base0000";
const MAIN: &str = "refs/heads/main";
const HEAD: &str = "sha42";
const BOT: &str = "github-actions[bot]";
const UNATTENDED: &str = "project = \"widget\"\n\n[approvals]\npolicy = \"unattended\"\n\n[review]\nverdicts_needed = 1\nblock_on = \"blocker\"\n";

/// PR 42 that closes task 7, leased by `author`, on a base with `config`.
fn setup(config: &str, body: &str) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.issue(7, "task", &["bosun:state/review"], "Do it.");
    fake.comment(
        7,
        &common::lease_note("author", "2026-12-05T12:00:00Z", "src/**"),
    );
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", body);
    fake.pull_file(42, "src/a.rs", "modified", 1, 0, Some("@@ -1 +1 @@\n+x"));
    fake.content(".bosun/bosun.toml", BASE, config);
    fake.content(".bosun/bosun.toml", MAIN, config);
    fake.content(
        "governance/owners.toml",
        BASE,
        "[[owner]]\ngithub = \"ada\"\n",
    );
    fake
}

fn verdict(v: &str, confidence: f64, escalate: bool) -> String {
    json!({"pr": 42, "head_sha": HEAD, "verdict": v, "confidence": confidence, "findings": [],
        "escalate_risk": escalate})
    .to_string()
}

/// `session` posts a verdict comment and the workflow applies it.
fn post(fake: &FakeGithub, session: &str, input: &str) -> Value {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", session)
        .args(["verdict", "comment", "--from", "-"])
        .write_stdin(input.to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", one_object(&out.stdout));
    apply_last(fake)
}

fn apply_last(fake: &FakeGithub) -> Value {
    let id = fake.comments_of(42).last().unwrap().id.to_string();
    let (code, v) = run(fake, "session_ci", NOW, &["verdict", "apply", &id]);
    assert_eq!(code, 0, "{v}");
    v
}

/// A record on the head, bound to a verdict workflow run by the fake.
fn seed(fake: &FakeGithub, session: &str, head: &str, confidence: f64) {
    fake.comment_by(
        42,
        BOT,
        &format!(
            "Review verdict: x.\n\n{{\"bosun\":\"verdict\",\"session\":\"{session}\",\"head_sha\":\"{head}\",\"approved\":true,\"confidence\":{confidence},\"major\":0}}"
        ),
    );
}

fn last(fake: &FakeGithub) -> (String, String) {
    let s = fake.statuses_of(HEAD);
    let s = s
        .iter()
        .rfind(|s| s["context"] == "review-verdict")
        .unwrap();
    let get = |k: &str| s[k].as_str().unwrap().to_string();
    (get("state"), get("description"))
}

fn red(fake: &FakeGithub, why: &str) {
    let (state, d) = last(fake);
    assert_eq!(state, "failure", "{d}");
    assert!(d.contains(why), "{d}");
}

fn green(fake: &FakeGithub) {
    let (state, d) = last(fake);
    assert_eq!(state, "success", "{d}");
}

#[test]
fn an_independent_verdict_at_090_is_green_and_below_it_is_red() {
    let fake = setup(UNATTENDED, "Closes #7");
    let v = post(&fake, "rev", &verdict("approve", 0.85, false));
    red(&fake, "confidence 0.85 is below 0.90");
    assert_eq!(v["data"]["status"], "failure");
    // The change needs no fix, only another reviewer: the task stays in review.
    assert_eq!(fake.labels_of(7), ["bosun:state/review"]);
    post(&fake, "rev", &verdict("approve", 0.9, false));
    green(&fake);
}

#[test]
fn the_author_session_never_turns_it_green() {
    // The lease holder, a wave agent of it, and its verdict relayed or relaying.
    for who in ["author", "author/r1"] {
        let fake = setup(UNATTENDED, "Closes #7");
        post(&fake, who, &verdict("approve", 0.99, false));
        red(&fake, "own session");
    }
    // The PR links nothing, but its commits name the session that wrote them.
    for trailer in [
        "Bosun-Session: author",
        "Claude-Session: https://claude.ai/code/author",
    ] {
        let fake = setup(UNATTENDED, "no task");
        fake.pull_commit_shas(42, &["c1"]);
        fake.git_commit_message("c1", &format!("feat: x\n\n{trailer}"));
        post(&fake, "author", &verdict("approve", 0.99, false));
        red(&fake, "own session");
        post(&fake, "rev", &verdict("approve", 0.95, false));
        green(&fake);
    }
}

#[test]
fn a_verdict_the_author_relays_is_not_independent() {
    let fake = setup(UNATTENDED, "Closes #7");
    let v: bosun::core::verdict::Verdict =
        serde_json::from_str(&verdict("approve", 0.95, false)).unwrap();
    let body = bosun::core::verdict::relayed_comment_body(&v, "rev", None, Some("author"));
    fake.comment(42, &body);
    apply_last(&fake);
    red(&fake, "own session");
}

#[test]
fn a_standing_independent_record_keeps_it_green_after_the_author_approves() {
    let fake = setup(UNATTENDED, "Closes #7");
    post(&fake, "rev", &verdict("approve", 0.95, false));
    seed(&fake, "rev", HEAD, 0.95);
    post(&fake, "author", &verdict("approve", 0.99, false));
    green(&fake);
    // A rejection still wins.
    post(&fake, "rev2", &verdict("request-changes", 0.9, false));
    assert_eq!(last(&fake).0, "failure");
}

#[test]
fn an_unbound_record_is_no_independent_verdict() {
    let fake = setup(UNATTENDED, "Closes #7");
    fake.raw_verdict_records();
    seed(&fake, "rev", HEAD, 0.95);
    post(&fake, "author", &verdict("approve", 0.99, false));
    red(&fake, "own session");
}

#[test]
fn verdicts_needed_two_wants_two_sessions() {
    let two = UNATTENDED.replace("verdicts_needed = 1", "verdicts_needed = 2");
    let fake = setup(&two, "Closes #7");
    seed(&fake, "rev/a", HEAD, 0.95);
    post(&fake, "rev/b", &verdict("approve", 0.95, false));
    red(&fake, "1/2");
    post(&fake, "other", &verdict("approve", 0.95, false));
    green(&fake);
}

#[test]
fn an_unreadable_input_is_red_with_the_reason() {
    let fake = setup(UNATTENDED, "Closes #7");
    fake.fail_path("/pulls/42/commits", 500);
    post(&fake, "rev", &verdict("approve", 0.95, false));
    red(&fake, "cannot check");
}

#[test]
fn a_pr_into_another_branch_is_judged_by_the_default_branch_too() {
    // A status belongs to the head, so a weaker branch must not mint a green one for main.
    let fake = setup(UNATTENDED, "Closes #7");
    fake.pull_set(42, "base", json!({"sha": "weak000", "ref": "weak"}));
    fake.content(".bosun/bosun.toml", "weak000", "project = \"widget\"\n");
    post(&fake, "author", &verdict("approve", 0.99, false));
    red(&fake, "own session");
}

#[test]
fn other_policies_are_unchanged() {
    for policy in ["quorum", "owner"] {
        let config = UNATTENDED.replace("\"unattended\"", &format!("\"{policy}\""));
        let fake = setup(&config, "Closes #7");
        post(&fake, "author", &verdict("approve", 0.85, false));
        green(&fake);
    }
}

#[test]
fn the_owner_clears_only_an_escalation_of_an_independent_verdict() {
    for (who, state) in [("author", "failure"), ("rev", "success")] {
        let fake = setup(UNATTENDED, "Closes #7");
        post(&fake, who, &verdict("approve", 0.95, true));
        assert_eq!(last(&fake).0, "failure");
        fake.review(42, "ada", "APPROVED", HEAD);
        let (_, v) = run(&fake, "session_ci", NOW, &["risk-check", "42"]);
        assert_eq!(last(&fake).0, state, "{who}: {v}");
    }
}

#[test]
fn a_reapplied_author_verdict_stays_red() {
    let fake = setup(UNATTENDED, "Closes #7");
    let v: bosun::core::verdict::Verdict =
        serde_json::from_str(&verdict("approve", 0.95, false)).unwrap();
    let body = bosun::core::verdict::comment_body(&v, "author", None);
    fake.comment(42, &body);
    run(&fake, "session_ci", NOW, &["risk-check", "42"]);
    red(&fake, "own session");
}

/// `bosun review-ci 42` with a reply of this confidence.
fn review_ci(fake: &FakeGithub, confidence: f64) -> FakeAnthropic {
    let ai = FakeAnthropic::start(&verdict("approve", confidence, false));
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    let config = format!("{UNATTENDED}mode = \"ci\"\n");
    std::fs::write(dir.path().join(".bosun/bosun.toml"), config).unwrap();
    let out = bosun()
        .current_dir(dir.path())
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_ANTHROPIC_API", ai.url())
        .env("ANTHROPIC_API_KEY", "sk-ant-test")
        .args(["review-ci", "42"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", one_object(&out.stdout));
    ai
}

#[test]
fn a_review_ci_verdict_is_independent_at_090_only() {
    let fake = setup(UNATTENDED, "Closes #7");
    review_ci(&fake, 0.85);
    red(&fake, "below 0.90");
    review_ci(&fake, 0.9);
    green(&fake);
}

#[test]
fn review_ci_does_not_count_the_authors_record() {
    // Issue 7 has no task metadata, so review-ci moves no task; its lease still excludes.
    let fake = setup(UNATTENDED, "Closes #7");
    seed(&fake, "author", HEAD, 0.99);
    review_ci(&fake, 0.86);
    red(&fake, "below 0.90");
}

#[test]
fn review_ci_is_told_to_block_instead_of_escalating() {
    let system = |base: &str| {
        let fake = setup(base, "Closes #7");
        let ai = review_ci(&fake, 0.95);
        ai.requests()[0].body["system"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let s = system(UNATTENDED);
    assert!(s.contains("unattended policy (D-033)"), "{s}");
    assert!(s.contains("do not set `escalate_risk`"), "{s}");
    assert!(s.contains("a finding with severity blocker"), "{s}");
    assert!(!s.contains("you set escalate_risk to true"), "{s}");
    assert!(!s.contains("a major finding"), "{s}");
    // The base decides: the checkout says unattended here too.
    let s = system(&UNATTENDED.replace("\"unattended\"", "\"quorum\""));
    assert!(!s.contains("unattended"), "{s}");
    assert!(s.contains("a finding with severity major, and you set escalate_risk to true"));
}

#[test]
fn a_session_the_pr_body_links_is_not_independent() {
    let url = "https://claude.ai/code/session_01Au";
    for body in [
        format!("no task\n\n{url}"),
        format!("[log]({url}?x=1), more"),
        "HTTPS://Claude.ai/code/session_01Au".to_string(),
    ] {
        let fake = setup(UNATTENDED, &body);
        for who in ["session_01Au", "session_01Au/r1"] {
            post(&fake, who, &verdict("approve", 0.95, false));
            red(&fake, "own session");
        }
        // Text only excludes: a session it does not name is judged as before.
        post(&fake, "session_01Aux", &verdict("approve", 0.95, false));
        green(&fake);
    }
}

#[test]
fn a_linked_issue_that_is_gone_does_not_hold_the_verdict() {
    let go = |setup_9: &dyn Fn(&FakeGithub)| {
        // Linked where no edit of the body can take it back.
        let fake = setup(UNATTENDED, "Closes #7");
        fake.pull_commit_shas(42, &["c1"]);
        fake.git_commit_message("c1", "feat: x\n\nCloses #9");
        setup_9(&fake);
        post(&fake, "rev", &verdict("approve", 0.95, false));
        last(&fake)
    };
    let comments = |fake: &FakeGithub, code| fake.fail_path("/issues/9/comments", code);
    // Missing, or deleted.
    assert_eq!(go(&|f| comments(f, 404)).0, "success");
    assert_eq!(
        go(&|f| {
            comments(f, 410);
            f.fail_path("/issues/9", 410);
        })
        .0,
        "success"
    );
    // Any other answer holds it: transferred, forbidden, broken, or an issue without its comments.
    for code in [301, 403, 500] {
        let (state, d) = go(&|f| {
            comments(f, code);
            f.fail_path("/issues/9", code);
        });
        assert_eq!(state, "failure", "{code}: {d}");
        assert!(d.contains("cannot check"), "{code}: {d}");
    }
    let (state, d) = go(&|f| {
        f.issue(9, "other", &[], "x");
        comments(f, 404);
    });
    assert_eq!(state, "failure", "{d}");
    // The leases of the other links still count.
    let fake = setup(UNATTENDED, "Closes #7, closes #9");
    comments(&fake, 404);
    post(&fake, "author", &verdict("approve", 0.95, false));
    red(&fake, "own session");
}

/// `bosun review-ci 42 --record` of an outcome file that is missing (`None`) or holds `text`.
fn record_outcome(fake: &FakeGithub, text: Option<&str>) -> (i32, Value) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    let config = "[review]\nmode = \"ci\"\n";
    std::fs::write(dir.path().join(".bosun/bosun.toml"), config).unwrap();
    let file = dir.path().join("outcome.json");
    if let Some(t) = text {
        std::fs::write(&file, t).unwrap();
    }
    let out = bosun()
        .current_dir(dir.path())
        .env("BOSUN_GITHUB_API", fake.url())
        .args(["review-ci", "42", "--head", HEAD, "--record"])
        .arg(&file)
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

#[test]
fn a_review_without_a_verdict_leaves_a_met_gate_green() {
    let refused = Some(r#"{"refused":"too large"}"#);
    for text in [None, refused] {
        let fake = setup(UNATTENDED, "Closes #7");
        post(&fake, "rev", &verdict("approve", 0.95, false));
        seed(&fake, "rev", HEAD, 0.95);
        green(&fake);
        let (code, v) = record_outcome(&fake, text);
        assert_eq!(code, 1, "{v}");
        assert_eq!(v["data"]["status"], Value::Null, "{v}");
        green(&fake);
    }
    // Red as before: too few, another head, the author's, or unbound records.
    for (session, head, confidence, raw) in [
        ("rev", HEAD, 0.87, false),
        ("rev", "old", 0.95, false),
        ("author", HEAD, 0.95, false),
        ("rev", HEAD, 0.95, true),
    ] {
        let fake = setup(UNATTENDED, "Closes #7");
        if raw {
            fake.raw_verdict_records();
        }
        seed(&fake, session, head, confidence);
        assert_eq!(record_outcome(&fake, refused).0, 1);
        red(&fake, "too large");
    }
    // A verdict against the head, of a session or of review-ci.
    let fake = setup(UNATTENDED, "Closes #7");
    post(&fake, "rev2", &verdict("request-changes", 0.9, false));
    seed(&fake, "rev", HEAD, 0.95);
    record_outcome(&fake, refused);
    red(&fake, "too large");
    let fake = setup(UNATTENDED, "Closes #7");
    fake.comment_by(42, BOT, "Review verdict: x.\n\n{\"bosun\":\"verdict\",\"session\":\"review-ci\",\"head_sha\":\"sha42\",\"approved\":false,\"confidence\":0.9,\"major\":0}");
    seed(&fake, "rev", HEAD, 0.95);
    record_outcome(&fake, refused);
    red(&fake, "too large");
    // Other policies are unchanged.
    let fake = setup(
        &UNATTENDED.replace("\"unattended\"", "\"quorum\""),
        "Closes #7",
    );
    post(&fake, "rev", &verdict("approve", 0.95, false));
    seed(&fake, "rev", HEAD, 0.95);
    record_outcome(&fake, refused);
    red(&fake, "too large");
}
