mod common;

use common::{TOKEN_CANARY, bosun, one_object};

/// Minimal valid arguments for every command (S1 Done when).
const CALLS: &[&[&str]] = &[
    &["prereqs", "plans/x.md"],
    &["join"],
    &["claim", "4"],
    &["heartbeat"],
    &["release", "4"],
    &["reap"],
    &["spawn", "7"],
    &["wave", "plan", "7"],
    &["wait", "--pr", "3"],
    &["msg", "session_x", "hello"],
    &["gate", "test"],
    &["risk-check", "3"],
    &["test-integrity"],
    &["review-pack", "3"],
    &["verdict", "post"],
    &["pr", "4"],
    &["ci-log", "3"],
    &["status"],
    &["mode"],
    &["heal"],
    &["digest"],
    &["metrics"],
    &["wave", "tick", "7"],
    &["ask", "4", "why?"],
    &["lesson", "add", "text"],
    &["lesson", "hit", "L-001"],
    &["hook", "pre-tool-use"],
    &["hook", "session-start"],
    &["hook", "stop"],
    &["doctor", "--full"],
    &["budget", "record", "4", "--provider", "generic"],
    &["fail", "4", "--signature", "E0308"],
    &["resume"],
    &["handoff"],
    &["progress", "--full"],
    &["budget", "check"],
    &["result", "4", "--outcome", "merged"],
    &["init"],
    &["revert", "3"],
    &["gate-missed"],
    &["intake", "x", "--source", "human"],
    &["main-health", "--result", "cancelled"],
    &["review-ci", "3"],
    &["pin"],
    &["notify"],
    &["answer", "4", "--slack-user", "U1"],
    &["setup-snippet"],
];

#[test]
fn help_lists_every_command() {
    let out = bosun().arg("--help").output().unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    for name in bosun::cli::COMMANDS {
        assert!(
            help.contains(&format!("  {name} ")),
            "missing {name} in:\n{help}"
        );
    }
}

#[test]
fn every_command_prints_one_envelope() {
    // An empty directory, not this repo: `gate test` must not run this crate's own tests.
    let empty = tempfile::tempdir().unwrap();
    for call in CALLS {
        if call[0] == "hook" {
            continue; // hooks print the Claude Code hook protocol, not an envelope (cli_hook.rs)
        }
        let out = bosun()
            .current_dir(empty.path())
            .args(*call)
            .write_stdin("")
            .output()
            .unwrap();
        let v = one_object(&out.stdout);
        for key in [
            "version",
            "command",
            "ok",
            "exit_code",
            "data",
            "error",
            "next",
        ] {
            assert!(v.get(key).is_some(), "{call:?}: no {key} in {v}");
        }
        assert_eq!(v["version"], 1);
        assert_eq!(
            i64::from(out.status.code().unwrap()),
            v["exit_code"].as_i64().unwrap(),
            "{call:?}"
        );
        if v["ok"] == false {
            assert!(
                !v["error"]["fix"].as_str().unwrap().trim().is_empty(),
                "{call:?}"
            );
        }
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!all.contains(TOKEN_CANARY), "{call:?} printed the token");
    }
}

#[test]
fn bad_flag_is_usage_exit_2_with_envelope() {
    let out = bosun().args(["claim", "--nope"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v = one_object(&out.stdout);
    assert_eq!(v["command"], "claim");
    assert_eq!(v["exit_code"], 2);
    assert_eq!(v["error"]["kind"], "usage");
    assert!(
        v["error"]["fix"]
            .as_str()
            .unwrap()
            .contains("bosun claim --help")
    );
}

#[test]
fn unknown_command_is_usage() {
    let out = bosun().arg("frobnicate").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v = one_object(&out.stdout);
    assert_eq!(v["command"], "unknown");
    assert_eq!(v["error"]["kind"], "usage");
}

#[test]
fn version_exits_0() {
    let out = bosun().arg("--version").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().starts_with("bosun "));
}

#[test]
fn json_flag_is_accepted() {
    let out = bosun().args(["--json", "status"]).output().unwrap();
    one_object(&out.stdout);
}

#[test]
fn no_command_is_usage_with_envelope() {
    for args in [&[][..], &["wave"][..]] {
        let out = bosun().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v = one_object(&out.stdout);
        assert_eq!(v["error"]["kind"], "usage");
    }
}

fn status_stderr(args: &[&str], verbose_env: bool) -> String {
    let fake = common::fake::FakeGithub::start();
    let mut cmd = bosun();
    cmd.env("BOSUN_GITHUB_API", fake.url())
        .env_remove("BOSUN_VERBOSE");
    if verbose_env {
        cmd.env("BOSUN_VERBOSE", "1");
    }
    let out = cmd.args(args).output().unwrap();
    one_object(&out.stdout);
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn verbose_flag_logs_api_calls() {
    let with_flag = status_stderr(&["-v", "status"], false);
    assert!(with_flag.contains("GET "), "stderr: {with_flag}");
    let with_env = status_stderr(&["status"], true);
    assert!(with_env.contains("GET "), "stderr: {with_env}");
    let neither = status_stderr(&["status"], false);
    assert!(!neither.contains("GET "), "stderr: {neither}");
}

#[test]
fn command_names_are_unique() {
    let mut names: Vec<&str> = bosun::cli::COMMANDS.to_vec();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "a command is listed twice");
}

#[test]
fn commands_equals_clap_subcommands() {
    use clap::CommandFactory;
    let cmd = bosun::cli::Cli::command();
    let clap_names: std::collections::BTreeSet<String> = cmd
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .collect();
    let listed: std::collections::BTreeSet<String> =
        bosun::cli::COMMANDS.iter().map(|s| s.to_string()).collect();
    let missing: Vec<_> = clap_names.difference(&listed).collect();
    let extra: Vec<_> = listed.difference(&clap_names).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "missing from COMMANDS: {missing:?}; not in clap: {extra:?}"
    );
}

#[test]
fn completions_prints_the_raw_script() {
    for (shell, mark) in [
        ("bash", "complete -F"),
        ("zsh", "#compdef bosun"),
        ("fish", "complete -c bosun"),
    ] {
        // Never refused by the repeat counter: a shell startup file may run it any number of times.
        for _ in 0..6 {
            let out = bosun()
                .env("CLAUDECODE", "1")
                .env_remove("CI")
                .env_remove("GITHUB_ACTIONS")
                .args(["completions", shell])
                .output()
                .unwrap();
            assert!(out.status.success(), "{shell}: {out:?}");
            let script = String::from_utf8(out.stdout).unwrap();
            assert!(script.contains(mark), "{shell}: {script}");
            assert!(!script.trim_start().starts_with('{'), "{script}");
        }
    }
}

#[test]
fn completions_for_an_unknown_shell_is_a_usage_envelope() {
    let out = bosun().args(["completions", "tcsh"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let v = one_object(&out.stdout);
    assert_eq!(v["command"], "completions");
    assert_eq!(v["error"]["kind"], "usage");
}
