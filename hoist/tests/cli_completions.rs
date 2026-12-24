//! `hoist completions <shell>` (spec §3): the script on stdout, with no repo, config or token.

mod common;

use common::hoist;

#[test]
fn every_shell_gets_a_script_that_names_the_commands_without_a_repo() {
    let empty = tempfile::tempdir().unwrap();
    for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
        let out = hoist()
            .current_dir(empty.path())
            .args(["completions", shell])
            .output()
            .unwrap();
        let script = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{shell}");
        assert!(script.contains("hoist"), "{shell}");
        assert!(script.contains("fleet"), "{shell}");
        assert!(out.stderr.is_empty(), "{shell}");
    }
    assert!(std::fs::read_dir(empty.path()).unwrap().next().is_none());
}

#[test]
fn json_is_a_usage_error_with_one_object() {
    let out = hoist()
        .args(["completions", "bash", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["command"], "completions");
    assert_eq!(v["exit_code"], 3);
    assert!(v["error"]["message"].as_str().unwrap().contains("--json"));
}

#[test]
fn an_unknown_shell_exits_3() {
    let out = hoist().args(["completions", "tcsh"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
}
