//! `hoard completions <shell>`: a script on stdout, no config, env or storage.

use std::process::Command;

fn hoard(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hoard"))
        .args(args)
        .env_clear()
        // Would be a config error for any command that reads settings.
        .env("HOARD_STORAGE", "nonsense")
        .output()
        .unwrap()
}

#[test]
fn prints_a_script_for_every_shell() {
    for (shell, marker) in [
        ("bash", "complete -F _hoard"),
        ("zsh", "#compdef hoard"),
        ("fish", "complete -c hoard"),
        ("powershell", "-CommandName 'hoard'"),
        ("elvish", "edit:completion:arg-completer[hoard]"),
    ] {
        let out = hoard(&["completions", shell]);
        assert_eq!(out.status.code(), Some(0), "{shell}");
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(script.contains(marker), "{shell}: {script}");
        assert!(out.stderr.is_empty(), "{shell}: stderr");
    }
}

#[test]
fn unknown_shell_is_a_usage_error() {
    let out = hoard(&["completions", "tcsh"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}
