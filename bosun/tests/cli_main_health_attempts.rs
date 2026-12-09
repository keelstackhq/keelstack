//! F3: the main-red issue body describes the latest attempt and the job's own result
//! (R3-01, R3-02, R3-04).
mod common;

use common::fake::FakeGithub;
use common::run;
use serde_json::{Value, json};

const NOW: &str = "2026-10-23T10:00:00Z";
const URL: &str = "https://github.test/acme/widget/actions/runs/9";

fn red_body(fake: &FakeGithub, url: &str) -> String {
    let (code, v) = run(
        fake,
        "session_a",
        NOW,
        &["main-health", "--result", "failure", "--run-url", url],
    );
    assert_eq!(code, 0, "{v}");
    let red: Vec<u64> = {
        let s = fake.state.lock().unwrap();
        s.issues
            .iter()
            .filter(|i| !i.is_pr && i.labels.iter().any(|l| l == "bosun:main-red"))
            .map(|i| i.number)
            .collect()
    };
    assert_eq!(red.len(), 1);
    fake.issue_state(red[0]).body
}

/// Run 9 whose latest attempt is `run_attempt`, with the jobs of each listed attempt.
fn seed(fake: &FakeGithub, run_attempt: u64, attempts: &[(u64, Value)]) {
    let mut s = fake.state.lock().unwrap();
    let mut r = common::fake::verdict_run_json(9);
    r["run_attempt"] = json!(run_attempt);
    s.verdict_runs.insert(9, r);
    for (n, jobs) in attempts {
        s.verdict_jobs.insert((9, *n), jobs.clone());
    }
}

fn has(body: &str, line: &str) -> bool {
    body.lines().any(|l| l == line)
}

#[test]
fn a_url_without_attempt_reads_the_latest_attempt() {
    let fake = FakeGithub::start();
    seed(
        &fake,
        2,
        &[
            (
                1,
                json!([
                    {"name": "ci", "conclusion": "success", "steps": [
                        {"name": "cargo test", "conclusion": "success"}]},
                    {"name": "ci-ok", "conclusion": "success", "steps": [
                        {"name": "check", "conclusion": "success"}]}]),
            ),
            (
                2,
                json!([
                    {"name": "lint", "conclusion": "failure", "steps": [
                        {"name": "Set up job", "conclusion": "success"},
                        {"name": "cargo clippy", "conclusion": "failure"}]},
                    {"name": "ci-ok", "conclusion": "failure", "steps": [
                        {"name": "check", "conclusion": "failure"}]}]),
            ),
        ],
    );
    let body = red_body(&fake, URL);
    assert!(has(&body, "class: test"), "{body}");
    assert!(has(&body, "job: `lint`"), "{body}");
    assert!(has(&body, "step: `cargo clippy`"), "{body}");
}

#[test]
fn an_attempt_in_the_url_is_read_as_given() {
    let fake = FakeGithub::start();
    seed(
        &fake,
        2,
        &[
            (
                1,
                json!([{"name": "build", "conclusion": "failure", "steps": [
                    {"name": "cargo build", "conclusion": "failure"}]}]),
            ),
            (
                2,
                json!([{"name": "lint", "conclusion": "failure", "steps": [
                    {"name": "cargo clippy", "conclusion": "failure"}]}]),
            ),
        ],
    );
    let body = red_body(&fake, &format!("{URL}/attempts/1"));
    assert!(has(&body, "job: `build`"), "{body}");
    assert!(has(&body, "step: `cargo build`"), "{body}");
}

#[test]
fn a_timed_out_job_with_a_cancelled_step_is_a_code_failure() {
    let fake = FakeGithub::start();
    seed(
        &fake,
        1,
        &[(
            1,
            json!([
                {"name": "ci", "conclusion": "timed_out", "steps": [
                    {"name": "Set up job", "conclusion": "success"},
                    {"name": "cargo test", "conclusion": "cancelled"}]},
                {"name": "ci-ok", "conclusion": "failure", "steps": [
                    {"name": "check", "conclusion": "failure"}]}]),
        )],
    );
    let body = red_body(&fake, URL);
    assert!(has(&body, "class: test"), "{body}");
    assert!(has(&body, "job: `ci`"), "{body}");
    assert!(has(&body, "step: `cargo test`"), "{body}");
}

#[test]
fn a_failed_job_without_steps_is_never_gate_skipped() {
    let fake = FakeGithub::start();
    seed(
        &fake,
        1,
        &[(
            1,
            json!([
                {"name": "ci", "conclusion": "failure", "steps": []},
                {"name": "ci-ok", "conclusion": "failure", "steps": [
                    {"name": "check", "conclusion": "failure"}]}]),
        )],
    );
    let body = red_body(&fake, URL);
    assert!(has(&body, "class: test"), "{body}");
    assert!(has(&body, "job: `ci`"), "{body}");
    assert!(has(&body, "step: (none)"), "{body}");
}

#[test]
fn gate_skipped_ignores_a_green_detect_job() {
    let fake = FakeGithub::start();
    seed(
        &fake,
        1,
        &[(
            1,
            json!([
                {"name": "detect", "conclusion": "success", "steps": [
                    {"name": "changes", "conclusion": "success"}]},
                {"name": "ci-bosun", "conclusion": "skipped", "steps": []},
                {"name": "ci-ok", "conclusion": "failure", "steps": [
                    {"name": "check", "conclusion": "failure"}]}]),
        )],
    );
    let body = red_body(&fake, URL);
    assert!(has(&body, "class: gate-skipped"), "{body}");
    assert!(has(&body, "job: `ci-ok`"), "{body}");
}
