//! `hoard doctor --json` and `hoard prune --json`: stdout is one JSON object, also on failure.

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn hoard(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hoard"))
        .args(args)
        .env_clear()
        .output()
        .unwrap()
}

/// The exit code and the one object on stdout (`from_slice` rejects anything after it).
fn json(args: &[&str]) -> (i32, Value) {
    let out = hoard(args);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let v = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: not one JSON object ({e}): {stdout}"));
    (out.status.code().unwrap(), v)
}

fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn doctor_reports_each_check() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["doctor", "--storage", "fs", "--fs-root", text(dir.path())];
    let (code, v) = json(&[&args[..], &["--json"]].concat());
    assert_eq!(code, 0);
    assert_eq!(
        v,
        serde_json::json!({"version": 1, "command": "doctor", "ok": true, "exit_code": 0,
            "checks": [{"name": "bucket read/write", "ok": true}]})
    );
    assert_eq!(
        String::from_utf8_lossy(&hoard(&args).stdout),
        "✓ bucket read/write\n"
    );
}

#[test]
fn doctor_failed_check_keeps_the_exit_code() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let args = ["doctor", "--storage", "fs", "--fs-root", text(file.path())];
    let (code, v) = json(&[&args[..], &["--json"]].concat());
    assert_eq!(code, 1);
    assert_eq!(hoard(&args).status.code(), Some(1));
    assert_eq!(v["ok"], false);
    assert_eq!(v["exit_code"], 1);
    assert_eq!(v["checks"][0]["ok"], false);
    assert!(
        v["checks"][0]["error"]
            .as_str()
            .unwrap()
            .contains("fs store")
    );
    assert!(v["error"].as_str().unwrap().contains("doctor check"));
}

#[test]
fn prune_reports_counts() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("hoard")).unwrap();
    let (code, v) = json(&[
        "prune",
        "--json",
        "--storage",
        "fs",
        "--fs-root",
        text(dir.path()),
        "--max-size",
        "1KB",
    ]);
    assert_eq!(code, 0);
    assert_eq!(
        v,
        serde_json::json!({"version": 1, "command": "prune", "ok": true, "exit_code": 0,
            "skipped_throttled": false, "listed": 0, "deleted": 0, "freed_bytes": 0,
            "remaining_bytes": 0, "max_bytes": 1000, "delete_errors": 0})
    );
}

#[test]
fn errors_before_the_run_are_json_too() {
    for command in ["doctor", "prune"] {
        // Setup error: the GitHub cache environment is missing (exit 1).
        let (code, v) = json(&[command, "--json", "--storage", "github"]);
        assert_eq!(code, 1, "{command}");
        assert_eq!(v["command"], command);
        assert_eq!(v["ok"], false);
        // Config error (exit 1) and usage error (exit 2).
        let (code, v) = json(&[command, "--json", "--storage", "r2"]);
        assert_eq!(code, 1, "{command}");
        assert!(v["error"].as_str().unwrap().contains("r2"), "{v}");
        let (code, v) = json(&[command, "--json=true"]);
        assert_eq!((code, &v["ok"]), (2, &Value::Bool(false)), "{v}");
        let (code, v) = json(&[command, "--json", "--bogus"]);
        assert_eq!(code, 2, "{command}");
        assert_eq!(v["command"], command);
        assert!(v["error"].as_str().unwrap().contains("--bogus"), "{v}");
    }
}

#[test]
fn json_holds_no_secrets() {
    let (code, v) = json(&["doctor", "--json", "--token=hunter2"]);
    assert_eq!(code, 1);
    assert!(!v.to_string().contains("hunter2"), "{v}");

    let endpoint = "ftp://user:hunter2@127.0.0.1/";
    let (code, v) = json(&[
        "doctor",
        "--json",
        "--storage",
        "r2",
        "--r2-endpoint",
        endpoint,
        "--r2-access-key-id",
        "k",
        "--r2-bucket",
        "b",
        "--r2-account-id",
        "a",
    ]);
    assert_eq!(code, 1);
    assert!(!v.to_string().contains("hunter2"), "{v}");
}
