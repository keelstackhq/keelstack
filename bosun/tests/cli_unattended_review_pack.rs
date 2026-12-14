//! The review pack under the unattended policy (D-033): the reviewer is told not to escalate.
mod common;

use std::process::Command;

use common::fake::FakeGithub;
use common::run;
use serde_json::json;

const T0: &str = "2026-10-22T10:00:00Z";

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

const NEEDLE: &str = "do not set `escalate_risk`";

/// A checkout with one commit whose `.bosun/bosun.toml` is `config`, and PR 42 on the fake.
fn pack_instructions(config: &str) -> String {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    git(dir, &["init", "-q"]);
    std::fs::create_dir_all(dir.join(".bosun")).unwrap();
    std::fs::write(dir.join(".bosun/bosun.toml"), config).unwrap();
    git(dir, &["add", "-A"]);
    git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "x",
        ],
    );
    let sha = git(dir, &["rev-parse", "HEAD"]);
    let fake = FakeGithub::start();
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", "");
    fake.pull_set(42, "head", json!({"sha": sha, "ref": "claude/x"}));
    fake.pull_file(42, "src/a.rs", "added", 1, 0, Some("@@ a"));
    let (code, v) = run(
        &fake,
        "s",
        T0,
        &["-C", dir.to_str().unwrap(), "review-pack", "42"],
    );
    assert_eq!(code, 0, "{v}");
    v["data"]["instructions"].as_str().unwrap().to_string()
}

#[test]
fn unattended_tells_the_reviewer_not_to_escalate() {
    let on = pack_instructions("[approvals]\npolicy = \"unattended\"\n");
    assert!(on.contains(NEEDLE), "{on}");
    assert!(on.contains("a harmful change is a blocker finding"), "{on}");
    let off = pack_instructions("[approvals]\npolicy = \"quorum\"\n");
    assert!(!off.contains(NEEDLE), "{off}");
}
