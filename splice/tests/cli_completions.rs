//! `splice completions <shell>` (spec §3).

mod common;

use common::splice_cmd;

#[test]
fn prints_a_script_for_every_shell_without_a_repo() {
    let dir = tempfile::tempdir().unwrap();
    for (shell, marker) in [
        ("bash", "complete -F _splice"),
        ("zsh", "#compdef splice"),
        ("fish", "complete -c splice"),
        ("powershell", "-CommandName 'splice'"),
        ("elvish", "edit:completion:arg-completer[splice]"),
    ] {
        let out = splice_cmd()
            .current_dir(dir.path())
            .env_clear()
            .args(["completions", shell])
            .assert()
            .success()
            .get_output()
            .clone();
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(script.contains(marker), "{shell}: {script}");
        assert!(out.stderr.is_empty(), "{shell}: stderr");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn unknown_shell_is_a_usage_error() {
    let out = splice_cmd()
        .args(["completions", "tcsh"])
        .assert()
        .code(2)
        .get_output()
        .clone();
    assert!(out.stdout.is_empty());
}

#[test]
fn json_is_one_object_carrying_the_script() {
    let out = splice_cmd()
        .args(["completions", "bash", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["command"], "completions");
    let lines = v["messages"].as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.as_str().unwrap().contains("complete -F _splice"))
    );
}
