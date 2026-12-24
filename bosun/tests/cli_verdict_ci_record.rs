//! A `review-ci` record (review mode b) counts for the other verdict readers: its rejection of
//! the head stands until the head changes, and nobody can write or clear one.
mod common;

use common::anthropic::FakeAnthropic;
use common::fake::{FakeGithub, review_jobs_with, review_run_json};
use common::{bosun, one_object, run, run_env};
use serde_json::{Value, json};

const NOW: &str = "2026-10-22T10:00:00Z";
const MAIN: &str = "refs/heads/main";
const HEAD: &str = "sha42";
const BOT: &str = "github-actions[bot]";
const WIDE: (&str, &str) = ("2000-01-01T00:00:00Z", "2099-12-31T00:00:00Z");

fn setup() -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", "no task");
    fake.pull_file(42, "src/a.rs", "modified", 1, 0, Some("@@ -1 +1 @@\n+x"));
    fake.content(".bosun/bosun.toml", MAIN, "");
    fake
}

fn approve(session: &str) -> String {
    let v: bosun::core::verdict::Verdict = serde_json::from_value(json!({"pr": 42,
        "head_sha": HEAD, "verdict": "approve", "confidence": 0.95}))
    .unwrap();
    bosun::core::verdict::comment_body(&v, session, None)
}

fn apply(fake: &FakeGithub, session: &str) -> Value {
    let id = fake.comment(42, &approve(session)).to_string();
    let (code, v) = run(fake, "session_ci", NOW, &["verdict", "apply", &id]);
    assert_eq!(code, 0, "{v}");
    v
}

fn ci_line(approved: bool, extra: &str) -> String {
    format!(
        "Review verdict: x.\n\n{{\"bosun\":\"verdict\",\"session\":\"review-ci\",\"head_sha\":\"{HEAD}\",\"approved\":{approved},\"confidence\":0.92,\"major\":0{extra}}}"
    )
}

/// A review-ci record the fake binds to a review workflow run.
fn ci(fake: &FakeGithub, approved: bool) {
    fake.comment_by(42, BOT, &ci_line(approved, ""));
}

fn last(fake: &FakeGithub) -> (String, String) {
    let s = fake.statuses_of(HEAD).pop().unwrap();
    let get = |k: &str| s[k].as_str().unwrap().to_string();
    (get("state"), get("description"))
}

/// The status after `session_a` approves.
fn after_approve(fake: &FakeGithub) -> String {
    apply(fake, "session_a");
    last(fake).0
}

#[test]
fn a_ci_rejection_blocks_a_later_session_approval() {
    let fake = setup();
    ci(&fake, false);
    let v = apply(&fake, "session_a");
    let (state, d) = last(&fake);
    assert_eq!(state, "failure", "{d}");
    assert!(d.contains("review-ci"), "{d}");
    assert_eq!(v["data"]["sessions"], json!(["review-ci"]));
    // A CI rejection of another head says nothing about this one.
    let fake = setup();
    fake.comment_by(42, BOT, &ci_line(false, "").replace(HEAD, "old"));
    assert_eq!(after_approve(&fake), "success");
}

#[test]
fn no_ci_approval_clears_a_ci_rejection_of_the_same_head() {
    // In any order: a second review of the head cannot re-roll the first.
    for order in [[false, true], [true, false]] {
        let fake = setup();
        for approved in order {
            ci(&fake, approved);
        }
        assert_eq!(after_approve(&fake), "failure", "{order:?}");
    }
    // Nor one that names no run.
    let fake = setup();
    ci(&fake, false);
    fake.raw_verdict_records();
    ci(&fake, true);
    assert_eq!(after_approve(&fake), "failure");
}

#[test]
fn an_unbound_ci_rejection_still_blocks_and_an_unbound_approval_never_counts() {
    let fake = setup();
    fake.raw_verdict_records();
    ci(&fake, false);
    assert_eq!(after_approve(&fake), "failure");
    let low = approve("session_a").replace("0.95", "0.8");
    for (raw, state) in [(true, "failure"), (false, "success")] {
        let fake = setup();
        if raw {
            fake.raw_verdict_records();
        }
        ci(&fake, true);
        let id = fake.comment(42, &low).to_string();
        run(&fake, "session_ci", NOW, &["verdict", "apply", &id]);
        assert_eq!(last(&fake).0, state, "raw {raw}");
    }
}

#[test]
fn an_edited_ci_record_blocks() {
    // Anyone with write access can edit the record; what it said is then unknown.
    let fake = setup();
    ci(&fake, true);
    fake.last_comment(|c| c.updated_at = "2026-10-23T00:00:00Z".into());
    assert_eq!(after_approve(&fake), "failure");
}

#[test]
fn a_ci_record_of_a_stranger_is_ignored() {
    let fake = setup();
    fake.comment_by(42, "mallory", &ci_line(false, ""));
    assert_eq!(after_approve(&fake), "success");
}

#[test]
fn a_ci_approval_binds_only_to_the_review_run_that_wrote_it() {
    let step = "bosun review-ci record 42";
    let low = approve("session_a").replace("0.95", "0.8");
    // An approval whose run is changed, then a session's that is too weak alone: green only if
    // the CI approval binds.
    let go = |f: &dyn Fn(&mut Value), jobs: Value| {
        let fake = setup();
        let mut v = review_run_json(5, HEAD);
        f(&mut v);
        fake.verdict_run(5, v);
        fake.verdict_jobs(5, 1, jobs);
        fake.comment_by(42, BOT, &ci_line(true, ",\"run\":5,\"attempt\":1"));
        let id = fake.comment(42, &low).to_string();
        run(&fake, "session_ci", NOW, &["verdict", "apply", &id]);
        last(&fake).0 == "success"
    };
    let good = || review_jobs_with(step, "success", WIDE.0, WIDE.1);
    assert!(go(&|_| {}, good()));
    for (key, value) in [
        ("path", ".github/workflows/verdict.yml"),
        ("path", ".github/workflows/review.yml@refs/heads/evil"),
        ("event", "pull_request"),
        ("event", "workflow_dispatch"),
        ("head_sha", "other"),
        ("status", "queued"),
    ] {
        assert!(!go(&|v| v[key] = json!(value), good()), "{key} {value}");
    }
    for jobs in [
        review_jobs_with("bosun review-ci record 41", "success", WIDE.0, WIDE.1),
        review_jobs_with(step, "failure", WIDE.0, WIDE.1),
        review_jobs_with(step, "success", WIDE.0, "2000-01-02T00:00:00Z"),
        common::fake::verdict_jobs_with(step, "success", WIDE.0, WIDE.1),
    ] {
        assert!(!go(&|_| {}, jobs.clone()), "{jobs}");
    }
}

#[test]
fn nobody_can_name_its_session_review_ci() {
    for who in ["review-ci", "review-ci/x", "Review-CI"] {
        // The commands refuse it.
        let json = json!({"pr": 42, "head_sha": HEAD, "verdict": "approve", "confidence": 0.95});
        for cmd in ["post", "comment"] {
            let fake = setup();
            let out = bosun()
                .env("BOSUN_GITHUB_API", fake.url())
                .env("BOSUN_SESSION", who)
                .args(["verdict", cmd, "--from", "-"])
                .write_stdin(json.to_string())
                .output()
                .unwrap();
            let v = one_object(&out.stdout);
            assert_eq!(out.status.code(), Some(2), "{who} {cmd}: {v}");
            assert!(v["error"]["message"].as_str().unwrap().contains("reserved"));
            assert!(fake.comments_of(42).is_empty() && fake.statuses_of(HEAD).is_empty());
        }
        // So does the workflow, for a comment written by hand.
        let fake = setup();
        ci(&fake, false);
        let before = fake.comments_of(42).len();
        let v = apply(&fake, who);
        let why = v["data"]["refused"].as_str().unwrap();
        assert!(why.contains("reserved"), "{why}");
        assert_eq!(fake.comments_of(42).len(), before + 1);
        assert!(fake.statuses_of(HEAD).is_empty());
        assert_eq!(after_approve(&fake), "failure", "{who}");
        // And its comment is no approval for another session's status.
        let fake = setup();
        fake.comment(42, &approve(who));
        let id = fake.comment(42, &approve("s").replace("0.95", "0.8"));
        run(&fake, "c", NOW, &["verdict", "apply", &id.to_string()]);
        assert_eq!(last(&fake).0, "failure", "{who}");
        // review-loop does not count it either.
        let (_, v) = run(&fake, "s", NOW, &["review-loop", "42"]);
        assert_eq!(v["data"]["step"], "fix", "{who}: {v}");
        let fake = setup();
        fake.comment(42, &approve(who));
        let (_, v) = run(&fake, "s", NOW, &["review-loop", "42"]);
        assert_eq!(v["data"]["step"], "spawn-reviewer", "{who}: {v}");
    }
}

/// `bosun review-ci 42` in run 5 (attempt 1); its record then reads as the workflow bot's.
fn review_ci(fake: &FakeGithub, verdict: &str) {
    let ai = FakeAnthropic::start(
        &json!({"pr": 42, "head_sha": HEAD, "verdict": verdict, "confidence": 0.92}).to_string(),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(
        dir.path().join(".bosun/bosun.toml"),
        "[review]\nmode = \"ci\"\n",
    )
    .unwrap();
    let out = bosun()
        .current_dir(dir.path())
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_ANTHROPIC_API", ai.url())
        .env("ANTHROPIC_API_KEY", "sk-ant-test")
        .env("BOSUN_RUN_ID", "5")
        .env("BOSUN_RUN_ATTEMPT", "1")
        .args(["review-ci", "42"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", one_object(&out.stdout));
    let mut s = fake.state.lock().unwrap();
    for c in s.comments.iter_mut().filter(|c| c.issue == 42) {
        if c.body.contains("\"review-ci\"") {
            c.user = BOT.into();
        }
    }
}

#[test]
fn review_ci_writes_a_record_that_binds_and_never_supersedes_its_own_rejection() {
    for (rejected, state) in [(false, "success"), (true, "failure")] {
        let fake = setup();
        if rejected {
            ci(&fake, false);
        }
        fake.verdict_run(5, review_run_json(5, HEAD));
        let jobs = review_jobs_with("bosun review-ci record 42", "success", WIDE.0, WIDE.1);
        fake.verdict_jobs(5, 1, jobs);
        review_ci(&fake, "approve");
        let (got, d) = last(&fake);
        assert_eq!(got, state, "{d}");
        assert_eq!(d.contains("review-ci (no approval"), rejected, "{d}");
        // The record binds: with it a session's weak approval is enough, unless one rejects.
        let id = (fake.comment(42, &approve("session_a").replace("0.95", "0.8"))).to_string();
        run(&fake, "session_ci", NOW, &["verdict", "apply", &id]);
        assert_eq!(last(&fake).0, state);
    }
}

#[test]
fn review_ci_does_not_overwrite_a_session_rejection() {
    let fake = setup();
    let reject = approve("session_a").replace("\"approve\"", "\"request-changes\"");
    fake.comment(42, &reject);
    review_ci(&fake, "approve");
    assert_eq!(last(&fake).0, "failure");
}

#[test]
fn an_owner_cannot_clear_an_escalation_over_a_ci_rejection() {
    let fake = setup();
    fake.content(
        "governance/owners.toml",
        "base0000",
        "[[owner]]\ngithub = \"ada\"\n",
    );
    ci(&fake, false);
    let esc = approve("session_a").replace("\"escalate_risk\":false", "\"escalate_risk\":true");
    let id = fake.comment(42, &esc).to_string();
    run(&fake, "session_ci", NOW, &["verdict", "apply", &id]);
    fake.review(42, "ada", "APPROVED", HEAD);
    run(&fake, "session_ci", NOW, &["risk-check", "42"]);
    let s = fake.statuses_of(HEAD);
    let s = s
        .iter()
        .rfind(|s| s["context"] == "review-verdict")
        .unwrap();
    assert_eq!(s["state"], "failure", "{s}");
}

#[test]
fn review_loop_reads_the_ci_verdict_of_the_head() {
    let step = |fake: &FakeGithub| {
        let (code, v) = run(fake, "session_test", NOW, &["review-loop", "42"]);
        assert_eq!(code, 0, "{v}");
        v["data"]["step"].as_str().unwrap().to_string()
    };
    let fake = setup();
    ci(&fake, true);
    assert_eq!(step(&fake), "ready");
    ci(&fake, false);
    assert_eq!(step(&fake), "fix");
    fake.comment(42, &approve("session_a"));
    assert_eq!(step(&fake), "fix");
    // An approval that names no run is none: a reviewer is still needed.
    let fake = setup();
    fake.raw_verdict_records();
    ci(&fake, true);
    assert_eq!(step(&fake), "spawn-reviewer");
}

#[test]
fn in_checks_mode_only_the_apps_ci_record_counts() {
    let config = "[checks]\nmode = \"checks\"\napp_id = 4242\napp_slug = \"gate\"\n";
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), config).unwrap();
    for (author, step) in [("gate[bot]", "fix"), (BOT, "spawn-reviewer")] {
        let fake = setup();
        fake.comment_by(42, author, &ci_line(false, ""));
        let args = ["-C", dir.path().to_str().unwrap(), "review-loop", "42"];
        let (code, v) = run_env(&fake, "s", NOW, &args, &[]);
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["data"]["step"], step, "{author}: {v}");
    }
}
