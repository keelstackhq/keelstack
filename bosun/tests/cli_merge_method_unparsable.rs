//! `bosun merge` fails closed when the default branch's config does not parse: no guessed squash.
mod common;

use std::path::Path;
use std::process::Command;

use common::fake::FakeGithub;
use common::{bosun, lease_note, one_object};
use serde_json::Value;

const NOW: &str = "2026-11-10T10:00:00Z";
const LIVE: &str = "2026-11-10T11:00:00Z";
const REG: u64 = 50;
const ORCH: &str = "session_orch";

/// A checkout with one commit; `config` is the head's own `.bosun/bosun.toml` when given.
fn repo(config: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if let Some(c) = config {
        std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
        std::fs::write(dir.path().join(".bosun/bosun.toml"), c).unwrap();
    }
    for args in [
        vec!["init", "-q", "-b", "claude/t7"],
        vec!["add", "-A"],
        vec!["commit", "-q", "--allow-empty", "-m", "x"],
    ] {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(&args)
            .status()
            .unwrap();
        assert!(st.success());
    }
    dir
}

/// Task 7 in review with PR 20 (GitHub mode, every required check green on the head);
/// `base` is the default branch's config, `files` the PR's changed paths.
fn setup(
    base: Option<&str>,
    files: &[&str],
    head_config: Option<&str>,
) -> (FakeGithub, tempfile::TempDir) {
    let fake = FakeGithub::start();
    fake.issue(
        7,
        "the task",
        &["bosun:state/review"],
        "Do it.\n<!-- bosun:task {} -->",
    );
    fake.comment(7, &lease_note("session_w", LIVE, "**"));
    fake.pull(20, "t", "claude/t7", "Closes #7");
    fake.pull_as_issue(20, "t");
    for f in files {
        fake.pull_file(20, f, "modified", 1, 0, Some("@@ -1 +1 @@\n-a\n+b"));
    }
    if let Some(c) = base {
        fake.content(".bosun/bosun.toml", "refs/heads/main", c);
        fake.content(".bosun/bosun.toml", "main", c);
    }
    if let Some(c) = head_config {
        let head = fake.pull_head(20);
        fake.content(".bosun/bosun.toml", &head, c);
        fake.content(".bosun/bosun.toml", "claude/t7", c);
        fake.content(".bosun/bosun.toml", "refs/heads/claude/t7", c);
    }
    fake.issue(REG, "bosun registry", &["bosun:registry"], "");
    fake.comment(
        REG,
        &format!(
            "{{\"bosun\":\"join\",\"session\":\"{ORCH}\",\"origin\":\"local\",\"depth\":1,\"expires\":\"{LIVE}\"}}"
        ),
    );
    let head = fake.pull_head(20);
    for c in ["ci-ok", "risk-check", "review-verdict", "main-open"] {
        fake.status(&head, c, "success", "x");
    }
    (fake, repo(head_config))
}

fn run_as(fake: &FakeGithub, dir: &Path, session: &str, args: &[&str]) -> (i32, Value) {
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", session)
        .env("BOSUN_NOW", NOW)
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    if v["ok"] == false {
        assert!(
            !v["error"]["fix"].as_str().unwrap().trim().is_empty(),
            "{v}"
        );
    }
    (out.status.code().unwrap(), v)
}

fn merge(fake: &FakeGithub, dir: &Path, extra: &[&str]) -> (i32, Value) {
    let mut args = vec!["merge", "20"];
    args.extend_from_slice(extra);
    run_as(fake, dir, ORCH, &args)
}

fn merge_methods(fake: &FakeGithub) -> Vec<String> {
    (fake.requests().into_iter())
        .filter(|r| r.method == "PUT" && r.path.ends_with("/pulls/20/merge"))
        .map(|r| {
            let b: Value = serde_json::from_str(r.body.as_deref().unwrap_or("")).unwrap();
            b["merge_method"].as_str().unwrap_or("").to_string()
        })
        .collect()
}

#[test]
fn an_unparsable_base_config_refuses_the_merge() {
    let (fake, dir) = setup(Some("[merge\nkeep = = ="), &["README.md"], None);
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not parse"),
        "{v}"
    );
    assert!(merge_methods(&fake).is_empty());
}
