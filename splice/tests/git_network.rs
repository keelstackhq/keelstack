//! splice's own network git calls cannot hang: ssh never prompts, and a stalled HTTP transfer is
//! aborted. A user's own ssh command is never changed.

#![cfg(unix)]

mod common;

use common::splice_cmd;
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;

/// The arguments git passed to the `ssh` on `PATH` while splice listed a `ssh://` source.
fn ssh_args(gitconfig: &str, envs: &[(&str, &str)]) -> String {
    let bin = tempdir().unwrap();
    let log = bin.path().join("args");
    let ssh = bin.path().join("ssh");
    std::fs::write(
        &ssh,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = bin.path().join("gitconfig");
    std::fs::write(&config, gitconfig).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let dest = tempdir().unwrap();
    let mut cmd = splice_cmd();
    cmd.env("PATH", path)
        .env("GIT_CONFIG_GLOBAL", &config)
        .env_remove("GIT_SSH")
        .env_remove("GIT_SSH_COMMAND")
        .envs(envs.iter().copied())
        .args(["new", "ssh://git@example.invalid/o/r.git"])
        .arg(dest.path().join("out"))
        .args(["--yes", "--json"])
        .assert()
        .code(3);
    std::fs::read_to_string(log).unwrap()
}

#[test]
fn ssh_runs_in_batch_mode() {
    let args = ssh_args("", &[]);
    assert!(args.contains("-o BatchMode=yes"), "{args}");
}

#[test]
fn a_configured_ssh_command_is_left_alone() {
    let args = ssh_args("[core]\n\tsshCommand = ssh -o Mine=1\n", &[]);
    assert!(
        args.contains("Mine=1") && !args.contains("BatchMode"),
        "{args}"
    );
    let args = ssh_args("", &[("GIT_SSH_COMMAND", "ssh -o Env=1")]);
    assert!(
        args.contains("Env=1") && !args.contains("BatchMode"),
        "{args}"
    );
    let args = ssh_args("", &[("GIT_SSH", "ssh")]);
    assert!(!args.contains("BatchMode"), "{args}");
}
