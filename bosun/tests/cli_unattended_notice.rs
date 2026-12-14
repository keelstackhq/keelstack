//! The unattended notice (D-033): check summary, step summary, PR body block and label.
mod common;

use bosun::core::risk;
use common::fake::FakeGithub;
use common::{bosun, one_object};
use serde_json::{Value, json};

const BASE: &str = "base0000";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const MAIN: &str = "refs/heads/main";
const NOW: &str = "2026-12-05T10:00:00Z";
const PLAIN: &str = "@@ -0,0 +1,1 @@\n+x";
const CONFIG: &str = "project = \"widget\"\n\n[approvals]\npolicy = \"unattended\"\n\n[checks]\nmode = \"dual\"\napp_id = 4242\napp_slug = \"gate\"\n";
const RULES: &str = concat!(
    include_str!("../src/core/risk_default.toml"),
    "\n[[rule]]\nid = \"R-seven\"\nwhy = \"seven files\"\npaths = [\"seven/**\"]\n"
);
const HEADING: &str = "## Sensitive files (no approval needed)";
const LABEL: &str = "bosun:sensitive";

fn pr(files: &[&str]) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.pull(1, "change", "feature", "Body text.");
    fake.pull_as_issue(1, "change");
    fake.pull_set(1, "head", json!({"sha": HEAD, "ref": "feature"}));
    fake.content(
        "governance/owners.toml",
        BASE,
        "[[owner]]\ngithub = \"ada\"\n",
    );
    fake.content(".bosun/bosun.toml", BASE, CONFIG);
    fake.content(".bosun/bosun.toml", MAIN, CONFIG);
    fake.content(".bosun/risk.toml", BASE, RULES);
    for f in files {
        fake.pull_file(1, f, "modified", 1, 0, Some(PLAIN));
    }
    fake
}

fn check(fake: &FakeGithub, step: Option<&std::path::Path>, extra: &[&str]) -> (i32, Value) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(dir.path().join(".bosun/bosun.toml"), CONFIG).unwrap();
    let mut cmd = bosun();
    cmd.env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_SESSION", "session_test")
        .env("BOSUN_APP_TOKEN", "app-token-canary")
        .env_remove("GITHUB_STEP_SUMMARY");
    if let Some(p) = step {
        cmd.env("GITHUB_STEP_SUMMARY", p);
    }
    let out = cmd
        .arg("-C")
        .arg(dir.path())
        .args(["risk-check", "1"])
        .args(extra)
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

fn summary(fake: &FakeGithub) -> String {
    let runs: Vec<Value> = fake
        .check_runs_of(HEAD)
        .into_iter()
        .filter(|r| r["name"] == "risk-check")
        .collect();
    runs.last().unwrap()["output"]["summary"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_check_summary_names_every_evidence_path_and_the_ci_line() {
    let seven: Vec<String> = (1..=7).map(|i| format!("seven/f{i}.txt")).collect();
    let mut files: Vec<&str> = seven.iter().map(String::as_str).collect();
    files.push(".github/workflows/ci.yml");
    let fake = pr(&files);
    fake.pull_file(1, "assets/logo.png", "modified", 0, 0, None);
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 0, "{v}");
    let s = summary(&fake);
    for p in &seven {
        assert!(s.contains(p), "{p} missing: {s}");
    }
    assert!(!s.contains("more"), "{s}");
    assert!(s.contains("This PR changes what its own CI runs"), "{s}");
    assert!(s.contains("content not scanned: assets/logo.png"), "{s}");
}

#[test]
fn the_pr_body_gets_the_sensitive_block_and_loses_it_when_normal() {
    let fake = pr(&[".github/workflows/ci.yml", ".bosun/risk.toml"]);
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 0, "{v}");
    let body = fake.pull_body(1);
    assert!(body.contains(HEADING), "{body}");
    assert!(body.contains("Body text."), "{body}");
    assert!(body.contains("R-ci"), "{body}");
    assert!(!body.contains("Owner:"), "{body}");
    let paths = risk::note_paths(&body);
    assert!(
        paths.contains(&".github/workflows/ci.yml".to_string()),
        "{paths:?}"
    );
    // The PR is normal risk again.
    fake.pull_set(1, "head", json!({"sha": HEAD, "ref": "feature"}));
    let fake2 = pr(&["docs/a.md"]);
    fake2.pull_set(1, "body", json!(body));
    let (code, _) = check(&fake2, None, &[]);
    assert_eq!(code, 0);
    assert!(
        !fake2.pull_body(1).contains(HEADING),
        "{}",
        fake2.pull_body(1)
    );
}

#[test]
fn the_step_summary_file_gets_heading_pr_and_paths() {
    let fake = pr(&[".github/workflows/ci.yml"]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("summary.md");
    std::fs::write(&file, "previous\n").unwrap();
    let (code, v) = check(&fake, Some(&file), &[]);
    assert_eq!(code, 0, "{v}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("previous\n"), "{text}");
    assert!(
        text.contains(HEADING) || text.contains("Sensitive files"),
        "{text}"
    );
    assert!(text.contains("#1"), "{text}");
    assert!(text.contains(".github/workflows/ci.yml"), "{text}");
}

#[test]
fn the_label_is_set_and_a_refusal_is_only_noted() {
    let fake = pr(&[".github/workflows/ci.yml"]);
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 0, "{v}");
    assert!(fake.labels_of(1).contains(&LABEL.to_string()));
    assert_eq!(v["data"]["label"], "set", "{v}");

    let fake = pr(&[".github/workflows/ci.yml"]);
    fake.fail_path("/labels", 403);
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["label"], "not-set", "{v}");
    let s = summary(&fake);
    assert!(s.contains("label bosun:sensitive not set"), "{s}");
    assert!(s.contains("gh label create bosun:sensitive"), "{s}");
}

#[test]
fn a_normal_risk_pr_loses_the_label_and_dry_run_writes_none() {
    let fake = pr(&["docs/a.md"]);
    fake.label(1, LABEL);
    fake.pull_set(1, "labels", json!([{"name": LABEL}]));
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 0, "{v}");
    assert!(!fake.labels_of(1).contains(&LABEL.to_string()));

    let fake = pr(&[".github/workflows/ci.yml"]);
    let (code, v) = check(&fake, None, &["--dry-run"]);
    assert_eq!(code, 0, "{v}");
    assert!(fake.labels_of(1).is_empty());
}

#[test]
fn a_hard_stop_pr_keeps_the_risk_note_and_gets_no_label() {
    let fake = pr(&[".github/workflows/ci.yml"]);
    fake.pull_set(1, "changed_files", json!(9));
    let (code, v) = check(&fake, None, &[]);
    assert_eq!(code, 5, "{v}");
    let body = fake.pull_body(1);
    assert!(body.contains("## Risk: high"), "{body}");
    assert!(!body.contains(HEADING), "{body}");
    assert!(fake.labels_of(1).is_empty());
}
