//! `[[post]]` commands and migration steps (spec §8.1). Template commands are POSIX `sh -c` on
//! every OS; there is no `cmd /C`.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

use semver::Version;

use crate::error::SpliceError;
use crate::manifest::{PostCmd, When};
use crate::migrate::Step;

/// Where Git for Windows keeps its `sh.exe`, derived from `git --exec-path` (spec §10 item 19).
/// Walks up from the exec path (`<prefix>\mingw64\libexec\git-core`, also `mingw32` and
/// `clangarm64`) to the first directory with `bin\sh.exe`, else `usr\bin\sh.exe`. Pure: `exists`
/// answers whether a candidate file is there. Accepts `\` and `/`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sh_from_exec_path(exec_path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let sep = if exec_path.contains('\\') { '\\' } else { '/' };
    let trimmed = exec_path.trim();
    let parts: Vec<&str> = trimmed
        .split(['\\', '/'])
        .filter(|p| !p.is_empty())
        .collect();
    // A leading separator (`/c/Git/...`, `\\server\...`) belongs to the first piece.
    let lead = if trimmed.starts_with(['\\', '/']) {
        sep.to_string()
    } else {
        String::new()
    };
    for n in (1..parts.len()).rev() {
        let prefix = format!("{lead}{}", parts[..n].join(&sep.to_string()));
        for tail in [format!("bin{sep}sh.exe"), format!("usr{sep}bin{sep}sh.exe")] {
            let cand = format!("{prefix}{sep}{tail}");
            if exists(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// The POSIX `sh` on Windows: first on `PATH`, else Git for Windows' own, found from
/// `git --exec-path`. Missing is an environment error (exit 3).
#[cfg(windows)]
fn find_sh() -> Result<std::path::PathBuf, SpliceError> {
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join("sh.exe"))
            .find(|c| c.is_file())
    });
    if let Some(p) = on_path {
        return Ok(p);
    }
    let derived = Command::new("git")
        .arg("--exec-path")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            sh_from_exec_path(String::from_utf8_lossy(&o.stdout).trim(), |p| {
                Path::new(p).is_file()
            })
        });
    derived.map(std::path::PathBuf::from).ok_or_else(|| {
        SpliceError::Env(
            "template commands need a POSIX sh (`sh`), and none was found on PATH or next to git; \
             install Git for Windows or put sh on PATH"
                .into(),
        )
    })
}

#[cfg(windows)]
fn sh_command() -> Result<Command, SpliceError> {
    Ok(Command::new(find_sh()?))
}

#[cfg(not(windows))]
fn sh_command() -> Result<Command, SpliceError> {
    Ok(Command::new("sh"))
}

/// Whether an environment variable looks like a credential. The name is ASCII-uppercased and
/// split on `_` (empty segments ignored). It matches when the last segment is `TOKEN`, `PAT`, `SECRET`, `PASSWORD`, `PASSWD`, `PASSPHRASE`, `KEY`, `APIKEY`, `CREDENTIALS` or `DSN`
/// (`GH_TOKEN`, `MY_PAT`, `DB_PASSWORD`, `SOPS_AGE_KEY`), when it ends in `_TOKENS`, `KEY_B64`
/// or `DATABASE_URL`, when an
/// earlier segment is `TOKEN` or `SECRET` (`ACTIONS_ID_TOKEN_REQUEST_URL`), or when it starts
/// with `NPM_CONFIG_` and contains `_AUTH` (`npm_config_//registry.npmjs.org/:_authToken`).
/// `AWS_ACCESS_KEY_ID` (last segment `ID`) and `SSH_AUTH_SOCK` are kept. Non-UTF-8 names are
/// compared lossily (invalid bytes become U+FFFD, which never forms or hides a match).
fn is_secret_var(name: &OsStr) -> bool {
    let n = name.to_string_lossy().to_ascii_uppercase();
    let segs: Vec<&str> = n.split('_').filter(|s| !s.is_empty()).collect();
    let Some((last, rest)) = segs.split_last() else {
        return false;
    };
    matches!(
        *last,
        "TOKEN"
            | "PAT"
            | "SECRET"
            | "PASSWORD"
            | "PASSWD"
            | "PASSPHRASE"
            | "KEY"
            | "APIKEY"
            | "CREDENTIALS"
            | "DSN"
    ) || (*last == "TOKENS" && !rest.is_empty())
        || segs.ends_with(&["KEY", "B64"])
        || segs.ends_with(&["DATABASE", "URL"])
        || rest.iter().any(|s| matches!(*s, "TOKEN" | "SECRET"))
        || (n.starts_with("NPM_CONFIG_") && n.contains("_AUTH"))
}

/// Run `run` through the shell with `repo` as working directory and `envs` added. Our stdout is
/// for the report only: the child's stdout joins its stderr on ours, and both stream as they are
/// produced. Its stdin is closed.
fn run_shell(
    repo: &Path,
    run: &str,
    envs: &[(&str, String)],
) -> Result<std::io::Result<ExitStatus>, SpliceError> {
    let mut shell = sh_command()?;
    shell.args(["-c", run]);
    shell.current_dir(repo);
    // Template code must not see the update bot's token or other secrets (spec §8.1); our own git calls keep it.
    for (name, _) in std::env::vars_os() {
        if is_secret_var(&name) {
            shell.env_remove(name);
        }
    }
    // ...nor push with the credentials the update bot configured for splice's own git calls
    // (defense in depth; the Action also checks out without persisted credentials): drop every
    // inherited GIT_CONFIG_* injection, then reset credential helpers and the auth header.
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy();
        if n == "GIT_CONFIG_COUNT"
            || n == "GIT_CONFIG_PARAMETERS"
            || n.starts_with("GIT_CONFIG_KEY_")
            || n.starts_with("GIT_CONFIG_VALUE_")
        {
            shell.env_remove(&name);
        }
    }
    shell.env("GIT_CONFIG_COUNT", "2");
    shell.env("GIT_CONFIG_KEY_0", "credential.helper");
    shell.env("GIT_CONFIG_VALUE_0", "");
    shell.env("GIT_CONFIG_KEY_1", "http.https://github.com/.extraheader");
    shell.env("GIT_CONFIG_VALUE_1", "");
    shell.envs(envs.iter().map(|(k, v)| (*k, v.as_str())));
    let out = match stderr_stdio() {
        Ok(o) => o,
        Err(e) => return Ok(Err(e)),
    };
    // Never inherit stdin: a command that reads it would hang an agent holding a pipe open.
    shell
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::inherit());
    Ok(shell.status())
}

fn how(status: ExitStatus) -> String {
    match status.code() {
        Some(c) => format!("exit {c}"),
        None => "killed by a signal".to_string(),
    }
}

/// The directory a channel's post commands run in: the common directory prefix of its `only`
/// globs (`apps/site/**` -> `apps/site`). A glob's literal leading segments count; a last segment
/// without wildcards is a file and does not. `None` means the repo root (no `only`, or no common
/// directory).
pub fn only_root(only: &[String]) -> Option<String> {
    let mut common: Option<Vec<&str>> = None;
    for g in only {
        let segs: Vec<&str> = g.split('/').collect();
        let mut dir: Vec<&str> = Vec::new();
        for (i, seg) in segs.iter().enumerate() {
            let last = i + 1 == segs.len();
            if *seg == ".." {
                // A root must stay inside the repo: reject, no root.
                return None;
            }
            if last || seg.contains(['*', '?', '[', '{']) || seg.is_empty() || *seg == "." {
                break;
            }
            dir.push(seg);
        }
        common = Some(match common {
            None => dir,
            Some(c) => c
                .iter()
                .zip(&dir)
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| *a)
                .collect(),
        });
    }
    common.filter(|c| !c.is_empty()).map(|c| c.join("/"))
}

/// Whether `run` is only package-manager install commands (`pnpm install`, `npm ci && yarn add x`):
/// these need the manifest directory, so they run in the channel's `only` root. Every other post
/// command (`node scripts/agents-index.mjs`, ...) runs at the repo root.
pub fn is_install_cmd(run: &str) -> bool {
    let mut any = false;
    for seg in run.split([';', '&', '|', '\n']) {
        let mut w = seg.split_whitespace();
        let Some(first) = w.next() else { continue };
        let sub = w.next().unwrap_or("");
        if !(matches!(first, "pnpm" | "npm" | "yarn")
            && matches!(sub, "install" | "i" | "ci" | "add"))
        {
            return false;
        }
        any = true;
    }
    any
}

/// Why an install command cannot run in `dir`, if so: the directory is missing or has no
/// `package.json`.
fn skip_reason(dir: &Path) -> Option<&'static str> {
    if !dir.is_dir() {
        return Some("the directory does not exist");
    }
    if !dir.join("package.json").is_file() {
        return Some("no package.json there");
    }
    None
}

/// Run every command whose `when` contains `when`, in order, skipping repeats of an identical
/// `run` string. The shell is POSIX `sh -c` on every OS (on Windows Git for Windows' `sh.exe`, spec §10 item 19) with `repo` as working directory.
/// The command's stdout and stderr both go to our stderr (our stdout is the report only); with
/// its stdin is closed. A non-zero exit is an environment error (exit 3) naming the command.
pub fn run_post(repo: &Path, cmds: &[PostCmd], when: When) -> Result<(), SpliceError> {
    run_post_groups(repo, &[(&[], cmds)], when)
}

/// [`run_post`] for one channel: commands run in the [`only_root`] of `only`.
pub fn run_post_in(
    repo: &Path,
    only: &[String],
    cmds: &[PostCmd],
    when: When,
) -> Result<(), SpliceError> {
    run_post_groups(repo, &[(only, cmds)], when)
}

/// Groups of `(channel only globs, commands)`; the main template uses no globs. A command runs in
/// its group's root, once per (root, `run`). When the root is missing, or a pnpm/npm command has
/// no `package.json` there, the command is skipped with a message on stderr, never an error.
pub fn run_post_groups(
    repo: &Path,
    groups: &[(&[String], &[PostCmd])],
    when: When,
) -> Result<(), SpliceError> {
    let mut seen: Vec<(Option<String>, &str)> = Vec::new();
    for (only, cmds) in groups {
        let root = only_root(only);
        for cmd in cmds.iter().filter(|c| c.when.contains(&when)) {
            let key = (
                root.clone().filter(|_| is_install_cmd(&cmd.run)),
                cmd.run.as_str(),
            );
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            // Only install commands of a channel with an `only` root run there (and may be
            // skipped); everything else runs from the repo root and fails as before.
            let mut dir = repo.to_path_buf();
            if let Some(r) = root.as_ref().filter(|_| is_install_cmd(&cmd.run)) {
                dir = repo.join(r);
                if let Some(why) = skip_reason(&dir) {
                    eprintln!("skipped post command `{}` in `{r}`: {why}", cmd.run);
                    continue;
                }
            }
            let status = run_shell(&dir, &cmd.run, &[])?.map_err(|e| spawn_error(&cmd.run, &e))?;
            if !status.success() {
                return Err(SpliceError::Env(format!(
                    "post command `{}` failed ({})",
                    cmd.run,
                    how(status)
                )));
            }
        }
    }
    Ok(())
}

/// Run the migration steps in order (each paired with its migration's version), with
/// `SPLICE_FROM_VERSION` and `SPLICE_TO_VERSION` set. Output goes to our stderr like `run_post`.
/// A failure is an environment error (exit 3) naming the step, its version, `still` (which lock
/// still records what, e.g. `the lock still records 1.0.0`) and the command that restores the
/// previous state; the lock has not been written yet.
pub fn run_steps(
    repo: &Path,
    steps: &[(&Version, &Step)],
    from: &Version,
    to: &Version,
    still: &str,
) -> Result<(), SpliceError> {
    let envs = [
        ("SPLICE_FROM_VERSION", from.to_string()),
        ("SPLICE_TO_VERSION", to.to_string()),
    ];
    for (version, step) in steps {
        if let Some(d) = &step.description {
            eprintln!("migration {version}: {d}");
        }
        let restore =
            format!("{still}; `git checkout -- . && git clean -fd` restores the previous state");
        let status = run_shell(repo, &step.run, &envs)?.map_err(|e| {
            SpliceError::Env(format!(
                "cannot run migration step `{}` (migration {version}): {e}; {restore}",
                step.run
            ))
        })?;
        if !status.success() {
            return Err(SpliceError::Env(format!(
                "migration step `{}` (migration {version}) failed ({}); {restore}",
                step.run,
                how(status)
            )));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn stderr_stdio() -> std::io::Result<Stdio> {
    use std::os::fd::AsFd;
    Ok(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
}

#[cfg(windows)]
fn stderr_stdio() -> std::io::Result<Stdio> {
    use std::os::windows::io::AsHandle;
    Ok(Stdio::from(
        std::io::stderr().as_handle().try_clone_to_owned()?,
    ))
}

fn spawn_error(run: &str, e: &std::io::Error) -> SpliceError {
    SpliceError::Env(format!("cannot run post command `{run}`: {e}"))
}

#[cfg(test)]
mod token_tests {
    use super::is_secret_var;
    use std::ffi::OsStr;

    #[test]
    fn token_like_names() {
        let yes = [
            "TOKEN",
            "token",
            "PAT",
            "SECRET",
            "PASSWORD",
            "KEY",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "GH_ENTERPRISE_TOKEN",
            "GITHUB_ENTERPRISE_TOKEN",
            "NPM_TOKEN",
            "NODE_AUTH_TOKEN",
            "CARGO_REGISTRY_TOKEN",
            "ACTIONS_RUNTIME_TOKEN",
            "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
            "ACTIONS_ID_TOKEN_REQUEST_URL",
            "Github_Token",
            "MY_PAT",
            "my_pat",
            "CLIENT_SECRET",
            "DB_PASSWORD",
            "Db_Password",
            "SOPS_AGE_KEY",
            "APP_PRIVATE_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "X_SECRET_VALUE",
            "__TOKEN__",
            "DB_PASSWD",
            "STRIPE_APIKEY",
            "GCP_CREDENTIALS",
            "GH_TOKEN_FILE",
            "NPM_CONFIG__AUTH",
            "NPM_CONFIG__AUTHTOKEN",
            "npm_config_//registry.npmjs.org/:_authToken",
            "NPM_CONFIG_//REGISTRY.NPMJS.ORG/:_AUTH",
            "MY_TOKENS",
            "GPG_PASSPHRASE",
            "SIGNING_KEY_B64",
            "DATABASE_URL",
            "PROD_DATABASE_URL",
            "SENTRY_DSN",
        ];
        let no = [
            "TOKENIZER_PATH",
            "TOKENS",
            "PATH",
            "HOME",
            "SPLICE_TO_VERSION",
            "SPLICE_FROM_VERSION",
            "XTOKEN",
            "KEYBOARD",
            "PATTERN",
            "SECRETS_DIR",
            "PATH_KEYS",
            "NPM_CONFIG_REGISTRY",
            "AWS_ACCESS_KEY_ID",
            "SSH_AUTH_SOCK",
            "CREDENTIAL_HELPER_PATH",
            "KEY_ID",
            "REDIS_URL",
            "DSN_HOST",
            "",
        ];
        for n in yes {
            assert!(is_secret_var(OsStr::new(n)), "{n}");
        }
        for n in no {
            assert!(!is_secret_var(OsStr::new(n)), "{n}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn cmd(run: &str, when: &[When]) -> PostCmd {
        PostCmd {
            run: run.into(),
            when: when.to_vec(),
        }
    }

    fn has<'a>(files: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |p| files.contains(&p)
    }

    #[test]
    fn sh_found_next_to_git_for_windows() {
        let ep = r"C:\Program Files\Git\mingw64\libexec\git-core";
        let f = [r"C:\Program Files\Git\bin\sh.exe"];
        assert_eq!(sh_from_exec_path(ep, has(&f)).as_deref(), Some(f[0]));
    }

    #[test]
    fn sh_falls_back_to_usr_bin_and_forward_slashes() {
        let ep = "C:/Program Files/Git/mingw64/libexec/git-core";
        let f = ["C:/Program Files/Git/usr/bin/sh.exe"];
        assert_eq!(sh_from_exec_path(ep, has(&f)).as_deref(), Some(f[0]));
    }

    #[test]
    fn sh_prefers_bin_and_handles_variants() {
        for v in ["mingw32", "clangarm64"] {
            let ep = format!(r"D:\G\{v}\libexec\git-core");
            let f = [r"D:\G\usr\bin\sh.exe", r"D:\G\bin\sh.exe"];
            assert_eq!(sh_from_exec_path(&ep, has(&f)).as_deref(), Some(f[1]));
        }
    }

    #[test]
    fn sh_none_when_absent() {
        assert_eq!(
            sh_from_exec_path(r"C:\Git\mingw64\libexec\git-core", |_| false),
            None
        );
    }

    #[test]
    fn filters_by_when_and_dedupes_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let cmds = [
            cmd("echo a >> log", &[When::New]),
            cmd("echo b >> log", &[When::Update]),
            cmd("echo a >> log", &[When::New, When::Add]),
            cmd("echo c >> log", &[When::New]),
        ];
        run_post(dir.path(), &cmds, When::New).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("log")).unwrap(),
            "a\nc\n"
        );
    }

    #[test]
    fn only_root_is_the_common_dir_prefix() {
        let r = |g: &[&str]| only_root(&g.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(r(&["apps/site/**"]).as_deref(), Some("apps/site"));
        assert_eq!(
            r(&["apps/site/src/**", "apps/site/*.json"]).as_deref(),
            Some("apps/site")
        );
        assert_eq!(
            r(&["apps/site/**", "apps/docs/**"]).as_deref(),
            Some("apps")
        );
        assert_eq!(r(&["apps/site/package.json"]).as_deref(), Some("apps/site"));
        assert_eq!(r(&["**/*.md"]), None);
        assert_eq!(r(&["README.md"]), None);
        assert_eq!(r(&[]), None);
    }

    #[test]
    fn only_root_rejects_parent_segments() {
        let r = |g: &[&str]| only_root(&g.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(r(&["../x/**"]), None);
        assert_eq!(r(&["apps/../../x/**"]), None);
        assert_eq!(r(&["apps/site/**", "apps/../y/**"]), None);
    }

    #[test]
    fn install_cmd_detection_incl_chains() {
        for yes in [
            "pnpm install",
            "pnpm i",
            "npm ci",
            "yarn add x",
            "pnpm install && npm ci",
            "pnpm install; yarn add x",
            "pnpm install\nnpm ci",
        ] {
            assert!(is_install_cmd(yes), "{yes}");
        }
        for no in [
            "",
            "   ",
            "pnpm install && node x",
            "node x && pnpm install",
            "pnpm install | tee log",
            "pnpm install || true",
            "pnpm run build",
            "pnpm",
            "cd apps && pnpm install",
            "node scripts/agents-index.mjs",
        ] {
            assert!(!is_install_cmd(no), "{no}");
        }
    }

    #[test]
    fn install_in_a_missing_root_is_skipped_but_other_commands_run() {
        let dir = tempfile::tempdir().unwrap();
        let only = vec!["apps/site/**".to_string()];
        let cmds = [cmd("pnpm install", &[When::New])];
        // Not skipped, this would fail: the working directory does not exist.
        run_post_in(dir.path(), &only, &cmds, When::New).unwrap();
        assert!(!dir.path().join("apps").exists());
        let cmds = [
            cmd("pnpm install", &[When::New]),
            cmd("touch ran", &[When::New]),
        ];
        run_post_in(dir.path(), &only, &cmds, When::New).unwrap();
        assert!(dir.path().join("ran").exists());
    }

    #[test]
    fn failure_names_the_command_and_stops() {
        let dir = tempfile::tempdir().unwrap();
        let cmds = [
            cmd("exit 4", &[When::New]),
            cmd("touch after", &[When::New]),
        ];
        let e = run_post(dir.path(), &cmds, When::New).unwrap_err();
        assert_eq!(e.exit_code(), 3);
        assert!(e.to_string().contains("`exit 4`") && e.to_string().contains("exit 4"));
        assert!(!dir.path().join("after").exists());
    }
}
