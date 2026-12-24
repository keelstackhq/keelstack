//! `bosun advice build|show` on a small fixture repo.

mod common;

use std::path::Path;

use common::{bosun, one_object};
use serde_json::Value;

fn put(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(git.success());
    std::fs::create_dir_all(dir.path().join("bosun/src/core")).unwrap();
    put(
        dir.path(),
        "advice/usecases.toml",
        "topics = [\"security\", \"performance\"]\n[[usecase]]\nid = \"any\"\nwhen = \"You change anything.\"\nalways = true\n[[usecase]]\nid = \"rust\"\nwhen = \"You write Rust.\"\npaths = [\"**/*.rs\"]\n",
    );
    put(
        dir.path(),
        "advice/security/rules/a.toml",
        "[[rule]]\nid = \"SEC-RS-001\"\nlevel = \"must\"\napplies = [\"rust\"]\nrule = \"Deny unsafe.\"\nwhy = \"Memory.\"\nreviewed = \"2026-12-02\"\ncheck = { kind = \"review\" }\n",
    );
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

#[test]
fn advice_build_writes_and_check_names_stale_files() {
    let dir = repo();
    let root = dir.path();
    let (code, v) = advice(root, &["build", "--check"]);
    assert_eq!(code, 1, "{v}");
    assert!(!root.join("advice/dist").exists());
    let (code, v) = advice(root, &["build"]);
    assert_eq!(code, 0, "{v}");
    let json = std::fs::read(root.join("advice/dist/advice.json")).unwrap();
    assert_eq!(
        json,
        std::fs::read(root.join("bosun/src/core/advice.json")).unwrap()
    );
    assert!(root.join("advice/dist/advice.md").exists());
    assert!(root.join("advice/dist/security.md").exists());
    assert!(!root.join("advice/dist/performance.md").exists());
    let (code, v) = advice(root, &["build", "--check"]);
    assert_eq!(code, 0, "{v}");
    put(root, "advice/dist/security.md", "old\n");
    let (code, v) = advice(root, &["build", "--check"]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(
        v["data"]["stale"],
        serde_json::json!(["advice/dist/security.md"])
    );
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("advice/dist/security.md")
    );
}

#[test]
fn advice_build_lists_problems_and_needs_the_monorepo() {
    let dir = repo();
    put(dir.path(), "advice/security/short.md", &"line\n".repeat(26));
    let (code, v) = advice(dir.path(), &["build"]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["data"]["problems"].as_array().unwrap().len(), 1, "{v}");
    std::fs::remove_file(dir.path().join("advice/usecases.toml")).unwrap();
    let (code, v) = advice(dir.path(), &["build"]);
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("only in the keelstack monorepo")
    );
}

#[test]
fn advice_show_for_paths_and_usecases() {
    let dir = repo();
    let root = dir.path();
    assert_eq!(advice(root, &["build"]).0, 0);
    let (code, v) = advice(root, &["show", "src/a.rs"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["data"]["markdown"],
        "## Security\n\n### rust: You write Rust.\n- **SEC-RS-001** MUST. Deny unsafe. Why: Memory. Check: review.\n"
    );
    let (code, v) = advice(root, &["show", "README.md"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["markdown"], "No advice rules match.\n");
    let (code, v) = advice(root, &["show", "--usecase", "rust", "--json"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["rules"][0]["id"], "SEC-RS-001");
    // No tracked Rust file yet, so the use case is not active.
    let (_, v) = advice(root, &["show", "--json"]);
    assert_eq!(v["data"]["rules"], serde_json::json!([]));
    put(root, ".bosun/advice.toml", "[use]\nrust = [\"x/**\"]\n");
    let (_, v) = advice(root, &["show", "--json", "--must", "--topic", "security"]);
    assert_eq!(v["data"]["rules"][0]["id"], "SEC-RS-001", "{v}");
    let (code, v) = advice(root, &["show", "--usecase", "nope"]);
    assert_eq!(code, 1, "{v}");
    assert!(
        v["error"]["fix"].as_str().unwrap().contains("any, rust"),
        "{v}"
    );
}
