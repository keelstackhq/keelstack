//! `bosun advice check|sources`, the session-start block, the pre-tool-use push and the review
//! pack section, on small fixtures.

mod common;

use std::path::Path;
use std::process::Command;

use common::fake::FakeGithub;
use common::{bosun, one_object, run};
use serde_json::{Value, json};

fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn rule(id: &str, level: &str, usecase: &str, text: &str, check: &str) -> String {
    format!(
        "[[rule]]\nid = \"{id}\"\nlevel = \"{level}\"\napplies = [\"{usecase}\"]\nrule = \"{text}\"\nwhy = \"Because.\"\nreviewed = \"2026-10-01\"\ncheck = {check}\n"
    )
}

/// A committed repo with a built advice index.
fn repo(rules: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(root.join("bosun/src/core")).unwrap();
    put(
        root,
        "advice/usecases.toml",
        "topics = [\"security\"]\n[[usecase]]\nid = \"any\"\nwhen = \"You change anything.\"\nalways = true\n[[usecase]]\nid = \"rust\"\nwhen = \"You write Rust.\"\npaths = [\"**/*.rs\"]\n",
    );
    put(root, "advice/security/rules/a.toml", rules);
    put(root, "advice/security/sources.toml", "# none yet\n");
    let out = bosun()
        .arg("-C")
        .arg(root)
        .args(["advice", "build"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    put(root, ".bosun/version", env!("CARGO_PKG_VERSION"));
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    dir
}

fn advice(root: &Path, args: &[&str]) -> (i32, Value) {
    let out = bosun()
        .arg("-C")
        .arg(root)
        .arg("advice")
        .args(args)
        .output()
        .unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

fn check_rules() -> String {
    [
        rule("SEC-ANY-001", "must", "any", "Pin the edition.", "{ kind = \"config\", file = \"Cargo.toml\", key = \"package.edition\", equals = \"2024\" }"),
        rule("SEC-ANY-002", "must", "any", "Stay small.", "{ kind = \"budget\", metric = \"size\", max = 10, unit = \"bytes\" }"),
        rule("SEC-RS-001", "must", "rust", "Show proof.", "{ kind = \"evidence\", what = \"proof\" }"),
    ]
    .concat()
}

#[test]
fn check_fails_on_config_budget_and_evidence_then_a_waiver_waives() {
    let dir = repo(&check_rules());
    let root = dir.path();
    put(root, "Cargo.toml", "[package]\nedition = \"2021\"\n");
    put(root, "a.rs", "fn main() {}\n");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "change"]);
    put(root, "m.json", "{\"size\": 11}");
    put(root, "body.md", "Fix.\n");
    let args = ["check", "--metrics", "m.json", "--pr-body", "body.md"];
    let (code, v) = advice(root, &args);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["data"]["failed"]["count"], 3, "{v}");
    assert_eq!(v["data"]["failed"]["items"][0]["text"], "Pin the edition.");
    put(root, "body.md", "Advice:\n- SEC-RS-001: ran it\n");
    put(root, "m.json", "{}");
    put(
        root,
        ".bosun/advice.toml",
        "[[waiver]]\nrule = \"SEC-ANY-001\"\nreason = \"upstream is not ready\"\nexpires = \"2026-11-01\"\n",
    );
    let (code, v) = advice(root, &args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["waived"]["count"], 1);
    assert_eq!(v["data"]["skipped"]["count"], 1);
    assert_eq!(v["data"]["passed"]["count"], 1);
    // Without --metrics and --pr-body nothing but config runs.
    let (code, v) = advice(root, &["check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["skipped"]["count"], 2, "{v}");
}

#[test]
fn sources_check_and_add_refuse_without_network() {
    let dir = repo(&check_rules());
    let (code, v) = advice(dir.path(), &["sources", "check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["attention"], false);
    let (code, v) = advice(
        dir.path(),
        &[
            "sources",
            "add",
            "http://x.example",
            "--topic",
            "security",
            "--id",
            "x",
        ],
    );
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("https"),
        "{v}"
    );
}

fn hook(root: &Path, name: &str, input: &Value) -> String {
    let fake = FakeGithub::start();
    let out = bosun()
        .current_dir(root)
        .env("BOSUN_GITHUB_API", fake.url())
        .args(["hook", name])
        .write_stdin(input.to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    if out.stdout.is_empty() {
        return String::new();
    }
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["hookSpecificOutput"]["permissionDecision"].is_null(),
        "{v}"
    );
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn edit(root: &Path, session: &str, rel: &str) -> String {
    hook(
        root,
        "pre-tool-use",
        &json!({"session_id": session, "tool_name": "Write", "cwd": root,
            "tool_input": {"file_path": root.join(rel), "content": "x"}}),
    )
}

#[test]
fn pre_tool_use_pushes_each_use_case_once_per_session() {
    let dir = repo(
        &[
            rule(
                "SEC-ANY-003",
                "must",
                "any",
                "Any rule.",
                "{ kind = \"review\" }",
            ),
            rule(
                "SEC-RS-002",
                "must",
                "rust",
                "Rust rule.",
                "{ kind = \"review\" }",
            ),
            rule(
                "SEC-RS-003",
                "should",
                "rust",
                "Soft rule.",
                "{ kind = \"review\" }",
            ),
        ]
        .concat(),
    );
    let root = dir.path();
    let first = edit(root, "s/1", "README.md");
    assert_eq!(
        first,
        "Advice for any (You change anything.)\n- SEC-ANY-003: Any rule."
    );
    let second = edit(root, "s/1", "new.rs");
    assert_eq!(
        second,
        "Advice for rust (You write Rust.)\n- SEC-RS-002: Rust rule."
    );
    assert_eq!(edit(root, "s/1", "new.rs"), "");
    assert!(root.join(".git/bosun/advice/s_1.json").exists());
    assert_eq!(edit(root, "s2", "/etc/hosts"), "");
}

#[test]
fn pre_tool_use_caps_the_text_and_names_the_rest() {
    let long = "word ".repeat(40);
    let rules: String = (1..=12)
        .map(|n| {
            rule(
                &format!("SEC-ANY-{n:03}"),
                "must",
                "any",
                &long,
                "{ kind = \"review\" }",
            )
        })
        .chain((1..=12).map(|n| {
            rule(
                &format!("SEC-RS-{n:03}"),
                "must",
                "rust",
                &long,
                "{ kind = \"review\" }",
            )
        }))
        .collect();
    let dir = repo(&rules);
    let text = edit(dir.path(), "s", "a.rs");
    assert!(text.len() <= 4096, "{}", text.len());
    // The specific use case goes first; `any` did not fit and is named.
    assert!(text.starts_with("Advice for rust "), "{text}");
    assert!(
        text.contains("also read: `bosun advice show --usecase any`"),
        "{text}"
    );
    // What did not fit comes with the next edit.
    let next = edit(dir.path(), "s", "a.rs");
    assert!(next.starts_with("Advice for any "), "{next}");
    assert_eq!(edit(dir.path(), "s", "a.rs"), "");
}

#[test]
fn session_start_adds_a_short_advice_block() {
    let dir = repo(&check_rules());
    let text = hook(dir.path(), "session-start", &json!({"cwd": dir.path()}));
    let start = text.find("Advice:").expect("advice block");
    assert!(
        text[start..].contains("bosun advice show <paths>"),
        "{text}"
    );
    assert!(text[start..].contains("Active use cases: any"), "{text}");
}

#[test]
fn review_pack_carries_the_base_rules_and_waivers() {
    let index = json!({"topics": ["security"], "sources": [],
        "usecases": [{"id": "rust", "when": "You write Rust.", "paths": ["**/*.rs"]}],
        "rules": [{"id": "SEC-RS-009", "level": "should", "applies": ["rust"],
            "rule": "Base rule.", "check": {"kind": "review"}, "topic": "security"}]});
    let fake = FakeGithub::start();
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", "");
    fake.pull_file(42, "src/a.rs", "modified", 1, 0, Some("@@ a"));
    fake.content("advice/dist/advice.json", "base0000", &index.to_string());
    fake.content(
        ".bosun/advice.toml",
        "base0000",
        "[[waiver]]\nrule = \"SEC-RS-009\"\nreason = \"not possible yet\"\nexpires = \"2027-01-01\"\n",
    );
    let (code, v) = run(&fake, "s", "2026-12-01T10:00:00Z", &["review-pack", "42"]);
    assert_eq!(code, 0, "{v}");
    let section = v["data"]["advice_rules"].as_str().unwrap();
    assert!(
        section.starts_with("## Advice rules for this diff\n"),
        "{section}"
    );
    assert!(
        section.contains("- SEC-RS-009 should: Base rule."),
        "{section}"
    );
    assert!(
        section.contains("SEC-RS-009 until 2027-01-01: not possible yet"),
        "{section}"
    );
    let instructions = v["data"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("advice_rules"), "{instructions}");
}

#[test]
fn a_bad_repo_config_fails_check_but_not_the_hooks_or_the_review_pack() {
    let dir = repo(&check_rules());
    let root = dir.path();
    put(root, ".bosun/advice.toml", "[uses]\nrust = []\n");
    let (code, v) = advice(root, &["check"]);
    assert_eq!(code, 1, "{v}");
    let message = v["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(".bosun/advice.toml") && message.contains("uses"),
        "{v}"
    );
    let text = hook(root, "session-start", &json!({"cwd": root}));
    assert!(text.contains("Active use cases: any"), "{text}");
    edit(root, "s", "a.rs");
    assert!(root.join(".git/bosun/advice/s.json").exists());

    let fake = FakeGithub::start();
    fake.pull_as_issue(42, "the pr");
    fake.pull(42, "the pr", "claude/x", "");
    fake.pull_file(42, "src/a.rs", "modified", 1, 0, Some("@@ a"));
    fake.content(".bosun/advice.toml", "base0000", "[uses]\n");
    let (code, v) = run(&fake, "s", "2026-12-01T10:00:00Z", &["review-pack", "42"]);
    assert_eq!(code, 0, "{v}");
    let section = v["data"]["advice_rules"].as_str().unwrap();
    assert!(
        section.contains("`.bosun/advice.toml` at base does not parse"),
        "{section}"
    );
}

#[test]
fn an_empty_pr_body_names_every_missing_rule_and_the_format() {
    let dir = repo(&check_rules());
    let root = dir.path();
    put(root, "body.md", "");
    // No evidence rule is selected: nothing changed that selects `rust`.
    let args = ["check", "--pr-body", "body.md"];
    let (code, v) = advice(root, &args);
    assert_eq!(code, 0, "{v}");
    put(root, "a.rs", "fn main() {}\n");
    git(root, &["add", "a.rs"]);
    git(root, &["commit", "-q", "-m", "rust"]);
    let (code, v) = advice(root, &args);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["data"]["failed"]["items"][0]["rule"], "SEC-RS-001");
    let detail = v["data"]["failed"]["items"][0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("`- SEC-RS-001: <proof>`") && detail.contains("under `Advice:`"),
        "{detail}"
    );
}
