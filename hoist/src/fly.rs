//! Running `fly` (the Fly.io CLI) for hoist: shared by the DNS address lookup, the R2
//! credential sink and the credential rotation.

use crate::auth::Secret;
use crate::error::HoistError;
use crate::seal::{Outcome, StoreError};
use regex::Regex;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// A Fly app name: letters, digits, `.`, `_` and `-`, starting with a letter or digit (so it
/// can never be read as a flag).
pub fn valid_app(app: &str) -> bool {
    app.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && app
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub fn fly_program() -> String {
    std::env::var("HOIST_FLY")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "fly".to_string())
}

/// Why `fly` cannot run, before anything needs it: `None` when the program is there.
pub fn missing() -> Option<String> {
    let program = fly_program();
    let there = |p: &Path| p.is_file() || (cfg!(windows) && p.with_extension("exe").is_file());
    let found = match Path::new(&program).components().count() > 1 {
        true => there(Path::new(&program)),
        false => std::env::var_os("PATH")
            .is_some_and(|all| std::env::split_paths(&all).any(|d| there(&d.join(&program)))),
    };
    (!found).then(|| {
        format!(
            "`{program}` (flyctl) is not installed, and the restart needs it: install it, set \
             HOIST_FLY to its path, or set `deploy = false`"
        )
    })
}

/// A `fly` that never sees hoist's tokens and runs in the repo dir (`-C`), so it reads that
/// project's `fly.toml` and not the one of the process's working directory. Its env is cleared
/// and only [`PASSED`] (plus `FLY_API_TOKEN`) come through; a caller that runs `fly` with a
/// credential's value sets `FLY_API_TOKEN` itself, which replaces the operator's.
pub fn fly_command(args: &[&str], dir: &Path) -> Command {
    command(&fly_program(), args, dir, std::env::vars_os())
}

fn command(
    program: &str,
    args: &[&str],
    dir: &Path,
    parent: impl IntoIterator<Item = (OsString, OsString)>,
) -> Command {
    let mut c = Command::new(program);
    c.args(args).current_dir(dir).env_clear();
    for (k, v) in parent {
        if k.to_str().is_some_and(|k| passes(k, cfg!(windows))) {
            c.env(k, v);
        }
    }
    c
}

/// Whether the parent's env var `k` reaches `fly`: `FLY_API_TOKEN` or a [`PASSED`] name.
/// Windows env names are case-insensitive (`Path`, `ComSpec`), Unix names exact.
fn passes(k: &str, windows: bool) -> bool {
    let is = |p: &str| {
        if windows {
            p.eq_ignore_ascii_case(k)
        } else {
            p == k
        }
    };
    is("FLY_API_TOKEN") || PASSED.iter().any(|p| is(p))
}

/// The env `fly` inherits: where to find programs and its config, temp dirs, proxies and CA
/// bundles. No token but `FLY_API_TOKEN` (not even `FLY_ACCESS_TOKEN`) ever reaches it.
pub const PASSED: [&str; 27] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "FLY_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "NO_PROXY",
    "no_proxy",
    "ALL_PROXY",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    // Windows: needed to start a process, find the profile and temp dir.
    "SYSTEMROOT",
    "SystemRoot",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "PATHEXT",
    "ComSpec",
    "windir",
    "ProgramData",
];

/// How long one `fly secrets import` or `fly secrets deploy` may take: a deploy waits for the
/// health checks of every machine.
const DEADLINE: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(20);
/// How long pipes are still served after `fly` ended: a child of it may keep them open.
const DRAIN: Duration = Duration::from_secs(1);
/// The most of a failed command's stderr that a message quotes, in characters.
const SAID: usize = 300;

/// How a started `fly` ended.
struct Ran {
    /// `Err`: killed at the deadline, or its exit status is unknown.
    status: Result<ExitStatus, String>,
    /// Whether it took all of its stdin.
    sent: Result<(), String>,
    stderr: Vec<u8>,
    /// The end of stderr was seen.
    whole: bool,
}

/// Run `cmd` with `input` on stdin until it ends or `deadline` passes, then kill and reap it.
/// The pipes are served on threads, so nothing it leaves running can block hoist. `Err`: it did
/// not start. (`fleet` has its own runner: it passes the whole env on and closes stdin.)
fn run(
    mut cmd: Command,
    input: Zeroizing<String>,
    deadline: Duration,
) -> Result<Ran, std::io::Error> {
    let started = Instant::now();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tell, sent) = mpsc::channel();
    let mut stdin = child.stdin.take().expect("piped stdin");
    std::thread::spawn(move || {
        let _ = tell.send(stdin.write_all(input.as_bytes()));
    });
    let (tell, said) = mpsc::channel();
    let mut from = child.stderr.take().expect("piped stderr");
    std::thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n @ 1..) = from.read(&mut buf) {
            if tell.send(buf[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    let status = loop {
        let why = match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < deadline => {
                std::thread::sleep(POLL);
                continue;
            }
            Ok(None) => format!("did not end within {}s and was killed", deadline.as_secs()),
            Err(e) => format!("did not finish: {e}"),
        };
        let _ = child.kill();
        let _ = child.wait();
        break Err(why);
    };
    let until = Instant::now() + DRAIN;
    let left = || until.saturating_duration_since(Instant::now());
    let mut stderr = Vec::new();
    let whole = loop {
        match said.recv_timeout(left()) {
            Ok(chunk) if !left().is_zero() => stderr.extend_from_slice(&chunk),
            Err(mpsc::RecvTimeoutError::Disconnected) => break true,
            _ => break false,
        }
    };
    let sent = match sent.recv_timeout(left()) {
        Ok(sent) => sent.map_err(|e| e.to_string()),
        Err(_) => Err("it did not read them".into()),
    };
    Ok(Ran {
        status,
        sent,
        stderr,
        whole,
    })
}

/// Store `pairs` as secrets of `app` and make its machines use them: `fly secrets import
/// --stage` (values on stdin, never argv), then `fly secrets deploy`. Two steps, so a failed
/// deploy is never taken for a value that was not stored. Each has [`DEADLINE`].
pub fn store_secrets(app: &str, dir: &Path, pairs: &[(&str, &Secret)]) -> Result<(), StoreError> {
    store(app, pairs, DEADLINE, &|args| fly_command(args, dir))
}

/// [`store_secrets`] with `fly` making the command of some arguments.
fn store(
    app: &str,
    pairs: &[(&str, &Secret)],
    deadline: Duration,
    fly: &dyn Fn(&[&str]) -> Command,
) -> Result<(), StoreError> {
    let place = format!("Fly app {app}");
    let failed =
        |why: String, ambiguous: bool| StoreError::one(HoistError::Io(why), ambiguous, &place);
    // Sized up front: a grown String would leave copies behind.
    let size = pairs.iter().map(|(n, v)| n.len() + v.expose().len() + 2);
    let mut lines = Zeroizing::new(String::with_capacity(size.sum()));
    for (name, value) in pairs {
        for part in [name, "=", value.expose(), "\n"] {
            lines.push_str(part);
        }
    }
    let ran = run(
        fly(&["secrets", "import", "--stage", "-a", app]),
        lines,
        deadline,
    )
    .map_err(|e| failed(format!("could not run `fly secrets import`: {e}"), false))?;
    // From here on fly may have stored the values, whatever it answers.
    let cmd = format!("`fly secrets import --stage -a {app}`");
    match ran.status {
        Err(why) => return Err(failed(format!("{cmd} {why}"), true)),
        Ok(s) if !s.success() => return Err(failed(format!("{cmd} failed ({s})"), true)),
        Ok(_) => {}
    }
    if let Err(e) = ran.sent {
        let why = format!("cannot send the values to `fly secrets import`: {e}");
        return Err(failed(why, true));
    }
    deploy_secrets(app, pairs, deadline, fly).map_err(|why| StoreError {
        outcome: Outcome::Staged,
        unclear: false,
        ..failed(
            format!(
                "the value is stored in Fly app {app}, but {why}; its machines may still run the \
                 old value"
            ),
            false,
        )
    })
}

/// `fly secrets deploy`: the machines of `app` take what is stored. An app that was never deployed
/// has nothing to update. `Err` says why, without the values of `pairs`.
///
/// `config` is a config folder no `fly secrets set` ever wrote to. flyctl asks for the secrets
/// version that its own last write saved in its config, which knows nothing of a write through the
/// API: with the operator's config the machines could keep older values. Without a saved version Fly
/// takes the current one.
pub fn deploy(
    app: &str,
    dir: &Path,
    config: &Path,
    pairs: &[(&str, &Secret)],
) -> Result<(), String> {
    deploy_secrets(app, pairs, DEADLINE, &|args| {
        let mut c = fly_command(args, dir);
        c.env("FLY_CONFIG_DIR", config);
        c
    })
}

fn deploy_secrets(
    app: &str,
    pairs: &[(&str, &Secret)],
    deadline: Duration,
    fly: &dyn Fn(&[&str]) -> Command,
) -> Result<(), String> {
    let cmd = format!("`fly secrets deploy -a {app}`");
    let ran = run(
        fly(&["secrets", "deploy", "-a", app]),
        Zeroizing::default(),
        deadline,
    )
    .map_err(|e| format!("could not run {cmd}: {e}"))?;
    let status = ran.status.map_err(|why| format!("{cmd} {why}"))?;
    // An app that was never deployed has nothing to update: its first deploy takes the staged
    // secrets. `fly` says the same when it only finds machines it does not manage, and those
    // still run the old value, so the machine list decides.
    let text = String::from_utf8_lossy(&ran.stderr);
    let none = text.contains("no machines available to deploy");
    if status.success() || (none && has_no_machines(app, fly)) {
        return Ok(());
    }
    let mut why = format!("{cmd} failed ({status})");
    // A cut-off stderr may end inside a value, which would then not be recognised.
    if ran.whole {
        let operator = std::env::var("FLY_API_TOKEN").unwrap_or_default();
        let operator = Zeroizing::new(operator);
        let mut hide: Vec<&str> = pairs.iter().map(|(_, v)| v.expose()).collect();
        hide.push(&operator);
        let said = one_line(&text, &hide);
        if !said.is_empty() {
            why = format!("{why}: {said}");
        }
    }
    Err(why)
}

/// The end of `text` (where a command says why it failed) on one line, without terminal codes and
/// without the values `hide`: neither whole nor any of their longer parts (a Fly token is a
/// scheme and a comma-separated list).
pub(crate) fn one_line(text: &str, hide: &[&str]) -> String {
    static CODES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").expect("valid"));
    let mut line = CODES
        .replace_all(text, "")
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut parts: Vec<&str> = Vec::new();
    for value in hide {
        parts.push(value.trim());
        let split = value.split(|c: char| c.is_whitespace() || c == ',');
        parts.extend(split.filter(|p| p.len() >= 8));
    }
    parts.retain(|p| !p.is_empty());
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for part in parts {
        line = line.replace(part, "[redacted]");
    }
    let skip = line.chars().count().saturating_sub(SAID);
    match skip {
        0 => line,
        _ => format!("…{}", line.chars().skip(skip).collect::<String>()),
    }
}

fn has_no_machines(app: &str, fly: &dyn Fn(&[&str]) -> Command) -> bool {
    fly(&["machine", "list", "-a", app, "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .is_some_and(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[cfg(unix)]
    fn child_env(parent: &[(&str, &str)]) -> Vec<String> {
        let parent: Vec<(OsString, OsString)> =
            parent.iter().map(|(k, v)| (k.into(), v.into())).collect();
        let out = command("/usr/bin/env", &[], Path::new("."), parent)
            .output()
            .expect("run /usr/bin/env");
        let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect();
        lines.sort();
        lines
    }

    #[test]
    #[cfg(unix)]
    fn fly_sees_only_the_allowlist_and_its_own_token() {
        let env = child_env(&[
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/op"),
            ("HTTPS_PROXY", "http://proxy:3128"),
            ("no_proxy", "localhost"),
            ("SSL_CERT_FILE", "/etc/ca.pem"),
            ("FLY_API_TOKEN", "fly-op"),
            ("FLY_ACCESS_TOKEN", "fly-other"),
            ("GH_PAT", "gh"),
            ("CLOUDFLARE_API_TOKEN", "cf"),
            ("AWS_SECRET_ACCESS_KEY", "aws"),
            ("MY_DEPLOY_SECRET", "x"),
        ]);
        assert_eq!(
            env,
            [
                "FLY_API_TOKEN=fly-op",
                "HOME=/home/op",
                "HTTPS_PROXY=http://proxy:3128",
                "PATH=/usr/bin:/bin",
                "SSL_CERT_FILE=/etc/ca.pem",
                "no_proxy=localhost",
            ]
        );
    }

    #[test]
    #[cfg(unix)]
    fn fly_keeps_its_config_dir() {
        let env = child_env(&[("FLY_CONFIG_DIR", "/cfg/fly"), ("XDG_CONFIG_HOME", "/cfg")]);
        assert_eq!(env, ["FLY_CONFIG_DIR=/cfg/fly", "XDG_CONFIG_HOME=/cfg"]);
    }

    #[test]
    fn windows_names_match_in_any_case_unix_names_exactly() {
        for k in [
            "Path",
            "PATH",
            "ComSpec",
            "COMSPEC",
            "windir",
            "ProgramData",
            "SystemRoot",
        ] {
            assert!(passes(k, true), "{k} on Windows");
        }
        assert!(passes("PATH", false));
        assert!(!passes("Path", false), "Unix env names are case-sensitive");
        assert!(!passes("fly_access_token", true));
        assert!(!passes("Fly_Api_Token", false));
    }

    #[test]
    #[cfg(unix)]
    fn a_callers_token_replaces_the_operators() {
        let parent: Vec<(OsString, OsString)> = vec![("FLY_API_TOKEN".into(), "fly-op".into())];
        let out = command("/usr/bin/env", &[], Path::new("."), parent)
            .env("FLY_API_TOKEN", "fly-cred")
            .output()
            .expect("run /usr/bin/env");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "FLY_API_TOKEN=fly-cred\n"
        );
    }

    /// `store` of one value with `script` as `fly` (its arguments are `$1`, `$2`...).
    #[cfg(unix)]
    fn stored(script: &str, deadline: Duration) -> (Result<(), StoreError>, Duration) {
        let started = Instant::now();
        let env: Vec<(OsString, OsString)> = vec![("PATH".into(), "/usr/bin:/bin".into())];
        let value = Secret::from("FlyV1 fm2_canary,fm2_second".to_string());
        let done = store("app", &[("KEY", &value)], deadline, &|args| {
            let args = [&["-c", script, "fly"], args].concat();
            command("/bin/sh", &args, Path::new("."), env.clone())
        });
        (done, started.elapsed())
    }

    #[cfg(unix)]
    const LONG: Duration = Duration::from_secs(60);

    #[test]
    #[cfg(unix)]
    fn a_hung_import_is_killed_and_may_have_stored_the_value() {
        let script = "case $2 in import) exec sleep 60;; esac";
        let (done, took) = stored(script, Duration::from_millis(300));
        let err = done.unwrap_err();
        assert_eq!(err.outcome, Outcome::Ambiguous);
        assert!(err.to_string().contains("was killed"), "{err}");
        assert!(took < Duration::from_secs(30), "{took:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_deploy_is_killed_and_the_value_is_staged() {
        // The sleep is a child of the shell: it survives the kill and holds the stderr pipe.
        let script = "case $2 in import) cat > /dev/null;; deploy) sleep 40; exit 0;; esac";
        let (done, took) = stored(script, Duration::from_millis(500));
        let err = done.unwrap_err();
        assert_eq!(err.outcome, Outcome::Staged);
        assert!(err.to_string().contains("was killed"), "{err}");
        assert!(took < Duration::from_secs(30), "{took:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_child_that_keeps_stderr_open_does_not_block_a_finished_deploy() {
        let script = "case $2 in import) cat > /dev/null;; deploy) sleep 40 & exit 0;; esac";
        let (done, took) = stored(script, LONG);
        assert!(done.is_ok(), "{done:?}");
        assert!(took < Duration::from_secs(30), "{took:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_failed_deploy_says_why_but_never_the_value() {
        let script = "case $2 in import) cat > /dev/null;; deploy) \
             printf '\\033[31mbad FlyV1 fm2_canary,fm2_second\\n or fm2_second\\033[0m\\nError: unhealthy\\n' >&2; \
             exit 1;; esac";
        let err = stored(script, LONG).0.unwrap_err();
        assert_eq!(err.outcome, Outcome::Staged);
        let text = err.to_string();
        assert!(
            text.contains("(exit status: 1): bad [redacted] or [redacted] Error: unhealthy;"),
            "{text}"
        );
    }

    #[test]
    fn the_quoted_stderr_is_its_short_end() {
        let said = one_line(&format!("{}\nError: x", "noise ".repeat(200)), &["", "ab"]);
        assert_eq!(said.chars().count(), SAID + 1);
        assert!(said.starts_with('…') && said.ends_with("noise Error: x"));
    }
}
