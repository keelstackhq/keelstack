//! `bosun merge` keeps the commits where the base config says so (plan r5 G4): `[merge]
//! keep_commits_when_changed` on the default branch, never the PR head, picks `merge` for a PR
//! that changes a matching path; an explicit `--method` wins; `pr --ready` leaves such a PR to the
//! orchestrator. R1-04: `BOSUN_HTTP_BUDGET_SECS` is honoured by `merge`.
mod common;

use std::path::Path;
use std::process::Command;

use common::fake::FakeGithub;
use common::{bosun, lease_note, one_object, stamps};
use serde_json::Value;

const NOW: &str = "2026-11-10T10:00:00Z";
const LIVE: &str = "2026-11-10T11:00:00Z";
const REG: u64 = 50;
const ORCH: &str = "session_orch";
const PIN: &str = "site/apps/site/src/data/hull/adopt.json";
const RULE: &str =
    "[merge]\nkeep_commits_when_changed = [\"site/apps/site/src/data/hull/adopt.json\"]\n";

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

/// (a) A changed path matches the base rule and no `--method`: a merge commit, and the output
/// says why (the path as an inert code span).
#[test]
fn a_matching_path_merges_with_a_merge_commit() {
    let (fake, dir) = setup(Some(RULE), &["README.md", PIN], None);
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(merge_methods(&fake), vec!["merge"]);
    assert_eq!(v["data"]["method"], "merge", "{v}");
    let why = v["data"]["method_why"].as_str().unwrap();
    assert!(why.contains(&format!("`{PIN}`")), "{why}");
    assert!(why.contains("keep_commits_when_changed"), "{why}");
}

/// (a) A rename away from a matching path changes it too.
#[test]
fn a_rename_from_a_matching_path_counts() {
    let (fake, dir) = setup(Some(RULE), &["site/other.json"], None);
    fake.renamed_from(20, PIN);
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(merge_methods(&fake), vec!["merge"]);
}

/// (b) No changed path matches: squash, as before.
#[test]
fn no_match_squashes() {
    let (fake, dir) = setup(Some(RULE), &["README.md"], None);
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(merge_methods(&fake), vec!["squash"]);
    assert_eq!(v["data"]["method"], "squash", "{v}");
    assert!(v["data"]["method_why"].as_str().is_some(), "{v}");
}

/// (c) An explicit `--method` wins over the rule.
#[test]
fn an_explicit_method_wins() {
    let (fake, dir) = setup(Some(RULE), &[PIN], None);
    let (code, v) = merge(&fake, dir.path(), &["--method", "squash"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(merge_methods(&fake), vec!["squash"]);
    assert_eq!(v["data"]["method"], "squash", "{v}");
    assert!(
        v["data"]["method_why"]
            .as_str()
            .unwrap()
            .contains("--method"),
        "{v}"
    );
}

/// (d) The rule only in the PR head's config (local checkout and head ref), not on the base: the
/// PR cannot switch the method, so squash.
#[test]
fn the_head_config_cannot_switch_the_method() {
    let (fake, dir) = setup(None, &[PIN], Some(RULE));
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(merge_methods(&fake), vec!["squash"]);
    assert_eq!(v["data"]["method"], "squash", "{v}");
}

/// (e) `pr --ready` on a matching PR turns on no auto-merge: the orchestrator merges it.
#[test]
fn ready_leaves_a_matching_pr_to_the_orchestrator() {
    let (fake, dir) = setup(Some(RULE), &[PIN], None);
    fake.enforce_checks(&["ci-ok", "risk-check", "review-verdict", "main-open"]);
    stamps::ready_all(&fake, dir.path());
    let (code, v) = run_as(&fake, dir.path(), "session_w", &["pr", "7", "--ready"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["ready"], "orchestrator", "{v}");
    assert_eq!(v["data"]["auto_merge"], false, "{v}");
    assert_eq!(fake.auto_merge_enabled(20), None);
    assert!(
        !fake
            .requests()
            .iter()
            .any(|r| r.path.ends_with("/merge")
                || r.body.as_deref().unwrap_or("").contains("AutoMerge")),
        "an auto-merge or merge call was made"
    );
    let next = serde_json::to_string(&v["next"]).unwrap();
    assert!(next.contains("bosun merge 20"), "{v}");
    assert!(!fake.pull_is_draft(20));
}

/// (e) The same PR without the rule still gets squash auto-merge.
#[test]
fn ready_without_a_match_still_turns_on_auto_merge() {
    let (fake, dir) = setup(Some(RULE), &["README.md"], None);
    fake.enforce_checks(&["ci-ok", "risk-check", "review-verdict", "main-open"]);
    stamps::ready_all(&fake, dir.path());
    let (code, v) = run_as(&fake, dir.path(), "session_w", &["pr", "7", "--ready"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(fake.auto_merge_enabled(20).as_deref(), Some("SQUASH"));
}

/// (f) The repository refuses merge commits: exit 5, the fix names the setting.
#[test]
fn merge_commits_not_allowed_names_the_setting() {
    let (fake, dir) = setup(Some(RULE), &[PIN], None);
    fake.fail_path_message(
        "/pulls/20/merge",
        405,
        "Merge commits are not allowed on this repository.",
    );
    let (code, v) = merge(&fake, dir.path(), &[]);
    assert_eq!(code, 5, "{v}");
    let fix = v["error"]["fix"].as_str().unwrap();
    assert!(fix.contains("Allow merge commits"), "{fix}");
    assert!(!fake.merged(20));
}

/// (g) R1-04: the merge budget honours `BOSUN_HTTP_BUDGET_SECS` (0 = no limit, a larger value
/// wins), never goes below 300 s otherwise, and has no limit in CI when the variable is unset.
#[test]
fn merge_budget_honours_the_variable() {
    use bosun::cli::merge::merge_budget;
    assert_eq!(merge_budget(None, false), 300);
    assert_eq!(merge_budget(None, true), 0);
    assert_eq!(merge_budget(Some("0"), false), 0);
    assert_eq!(merge_budget(Some("0"), true), 0);
    assert_eq!(merge_budget(Some("900"), false), 900);
    assert_eq!(merge_budget(Some("900"), true), 900);
    assert_eq!(merge_budget(Some("1"), false), 300);
    assert_eq!(merge_budget(Some("junk"), false), 300);
}

/// (g) Spec 01 states the real defaults, merge's included.
#[test]
fn spec_states_the_merge_budget() {
    let spec = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/spec/01-summary.md"),
    )
    .unwrap();
    assert!(spec.contains("`bosun merge` defaults to 300 s"), "spec 01");
    assert!(spec.contains("keep_commits_when_changed"), "spec 01");
}

/// (g) `0` really means no limit for merge: a merge after a retried 500 goes through.
#[test]
fn merge_with_no_limit_merges() {
    let (fake, dir) = setup(Some(RULE), &["README.md"], None);
    fake.fail_next(500, 1);
    let out = bosun()
        .env("BOSUN_GITHUB_API", fake.url())
        .env("BOSUN_SESSION", ORCH)
        .env("BOSUN_NOW", NOW)
        .env("BOSUN_HTTP_BUDGET_SECS", "0")
        .env("BOSUN_HTTP_MAX_SLEEP_MS", "10")
        .arg("-C")
        .arg(dir.path())
        .args(["merge", "20"])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{v}");
    assert!(fake.merged(20));
}
