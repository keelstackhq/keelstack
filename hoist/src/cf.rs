//! Cloudflare's own CLI, `cf`: hoist's way to the owner's sign-in (`cf auth login`), spec §19.11.
//!
//! `cf` never prints the token of its sign-in, so hoist asks it for the calls that need one: list,
//! create and delete API tokens. Those bodies hold names only. No secret value ever goes to `cf`: it
//! takes a body as an argument, and every program on the computer can read arguments.

use crate::fly::{PASSED, one_line};
use serde_json::{Value, json};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The program: `HOIST_CF`, else `cf` from the `PATH`.
fn program() -> String {
    let named = std::env::var("HOIST_CF").ok().filter(|p| !p.is_empty());
    // npm installs a script there.
    named.unwrap_or_else(|| if cfg!(windows) { "cf.cmd" } else { "cf" }.into())
}

const INSTALL: &str = "install it with `npm install -g cf` and sign in once with `cf auth login`";
/// How long one command may take.
const DEADLINE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(20);
/// What `cf` needs besides [`PASSED`]. Never a token: `cf` would use it instead of the sign-in.
const OWN: [&str; 7] = [
    "CLOUDFLARE_AUTH_PROFILE",
    "CLOUDFLARE_AUTH_USE_KEYRING",
    "CLOUDFLARE_COMPLIANCE_REGION",
    "CF_SEND_TELEMETRY",
    "DO_NOT_TRACK",
    // The keyring of a Linux desktop.
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
];
/// The most tokens per page that `cf user tokens list` takes.
const PER_PAGE: usize = 50;

/// `cf`, run in `dir`: a profile may be bound to a folder.
#[derive(Debug, Clone)]
pub struct Cf {
    pub dir: PathBuf,
}

/// `cf` gave no answer of the API.
#[derive(Debug)]
pub struct Failed {
    pub why: String,
    /// The call may have reached Cloudflare.
    pub maybe: bool,
}

/// The `cf` command of one API call, when it is one that needs the sign-in.
fn args(method: &str, path: &str, body: Option<&[u8]>) -> Option<Vec<String>> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let rest = path.strip_prefix("/user/tokens")?;
    let mut out = vec!["user", "tokens"];
    let body = body.map(String::from_utf8_lossy);
    let per_page = PER_PAGE.to_string();
    match (method, rest) {
        ("GET", "") => {
            let page = query.split('&').find_map(|p| p.strip_prefix("page="));
            out.extend([
                "list",
                "--per-page",
                &per_page,
                "--page",
                page.unwrap_or("1"),
            ]);
            if query.split('&').any(|p| p == "include_expired=true") {
                out.push("--include-expired");
            }
        }
        ("GET", "/permission_groups") => out.extend(["permission-groups", "list"]),
        ("POST", "") => out.extend(["create", "--body", body.as_deref()?]),
        ("DELETE", id) => {
            let id = id.strip_prefix('/')?;
            let plain = |c: char| c.is_ascii_alphanumeric();
            // An id never starts with `-`, so `cf` cannot read it as a flag.
            if id.is_empty() || !id.chars().all(plain) {
                return None;
            }
            out.extend(["delete", id, "--force"]);
        }
        _ => return None,
    }
    Some(out.into_iter().map(str::to_string).collect())
}

/// Read a pipe to its end on a thread, so a full one never blocks `cf`.
fn drain(mut from: impl Read + Send + 'static) -> mpsc::Receiver<Zeroizing<Vec<u8>>> {
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Zeroizing::new(Vec::with_capacity(64 * 1024));
        let _ = from.read_to_end(&mut all);
        let _ = tell.send(all);
    });
    said
}

fn ended(child: &mut Child) -> Result<bool, String> {
    let started = Instant::now();
    loop {
        let why = match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) if started.elapsed() < DEADLINE => {
                std::thread::sleep(POLL);
                continue;
            }
            Ok(None) => format!("did not end within {}s", DEADLINE.as_secs()),
            Err(e) => format!("did not finish: {}", e.kind()),
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(why);
    }
}

impl Cf {
    /// Whether this call goes through `cf`.
    pub fn takes(method: &str, path: &str, body: Option<&[u8]>) -> bool {
        args(method, path, body).is_some()
    }

    /// One API call: the status and body the API would have sent.
    pub fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), Failed> {
        let no = |why: String| Failed { why, maybe: false };
        let args = args(method, path, body).ok_or_else(|| no("`cf` has no such call".into()))?;
        let program = program();
        // What a message calls it: without a body.
        let name = format!("`{program} {}`", args[..3].join(" "));
        let mut command = Command::new(&program);
        command.args(&args).current_dir(&self.dir).env_clear();
        for (k, v) in std::env::vars_os() {
            let known = |k: &str| {
                PASSED.iter().chain(&OWN).any(|p| match cfg!(windows) {
                    true => p.eq_ignore_ascii_case(k),
                    false => *p == k,
                })
            };
            if k.to_str().is_some_and(known) {
                command.env(k, v);
            }
        }
        // Empty is not unset: `cf` would take a token from a `.env` in this folder before the
        // sign-in, and a variable that is set wins over the file.
        command.env("CLOUDFLARE_API_TOKEN", "");
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                no(format!(
                    "Cloudflare's CLI `{program}` does not start ({}): {INSTALL}, or set \
                     CLOUDFLARE_API_TOKEN",
                    e.kind()
                ))
            })?;
        let out = drain(child.stdout.take().expect("piped stdout"));
        let err = drain(child.stderr.take().expect("piped stderr"));
        let maybe = |why: String| Failed {
            why: format!("{name} {why}"),
            maybe: method != "GET",
        };
        let good = ended(&mut child).map_err(maybe)?;
        // A program it left running may keep a pipe open.
        let read = |pipe: mpsc::Receiver<Zeroizing<Vec<u8>>>| {
            pipe.recv_timeout(Duration::from_secs(5))
                .map_err(|_| maybe("did not close its output".into()))
        };
        let (out, err) = (read(out)?, read(err)?);
        if good {
            let result: Value = serde_json::from_slice(&out)
                .map_err(|_| maybe(format!("did not print JSON; {}", another(&program))))?;
            let mut answer = json!({ "success": true });
            if method == "GET" && path.split('?').next() == Some("/user/tokens") {
                // `cf` prints the page alone: a short one is the last one.
                answer["result_info"] = json!({ "per_page": PER_PAGE });
            }
            answer["result"] = result;
            let body = serde_json::to_vec(&answer).expect("a JSON value serializes");
            return Ok((200, body));
        }
        let text = String::from_utf8_lossy(&err);
        let said = text
            .find("{\"error\"")
            .and_then(|at| {
                let mut all = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
                all.next()?.ok()
            })
            .map(|mut v| v["error"].take());
        let Some(error) = said else {
            let why = one_line(&text, &[]);
            return Err(maybe(format!("failed: {why}. {}", another(&program))));
        };
        let message = one_line(error["message"].as_str().unwrap_or("no reason given"), &[]);
        match error["status"].as_u64().and_then(|s| u16::try_from(s).ok()) {
            Some(401) => Err(no(format!(
                "Cloudflare does not accept the sign-in of `{program}`: run `{program} auth login`"
            ))),
            Some(status) if status >= 400 => {
                let body = json!({ "success": false, "errors": [{ "message": message }] });
                Ok((
                    status,
                    serde_json::to_vec(&body).expect("a JSON value serializes"),
                ))
            }
            // Nobody signed in: `cf` sent nothing.
            _ if message.contains("auth login") => Err(no(format!(
                "`{program}` is not signed in to Cloudflare: run `{program} auth login` once"
            ))),
            _ => Err(maybe(format!("failed: {message}"))),
        }
    }
}

/// Cloud Foundry's CLI has the same name.
fn another(program: &str) -> String {
    format!(
        "Is `{program}` Cloudflare's CLI? `npm install -g cf` installs it as `cloudflare` too: set \
         HOIST_CF=cloudflare"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(method: &str, path: &str, body: Option<&str>) -> Option<String> {
        args(method, path, body.map(str::as_bytes)).map(|a| a.join(" "))
    }

    #[test]
    fn only_the_calls_about_api_tokens_go_through_cf() {
        let list = "user tokens list --per-page 50 --page";
        assert_eq!(line("GET", "/user/tokens", None), Some(format!("{list} 1")));
        assert_eq!(
            line("GET", "/user/tokens?page=2", None),
            Some(format!("{list} 2"))
        );
        assert_eq!(
            line("GET", "/user/tokens?include_expired=true&page=1", None),
            Some(format!("{list} 1 --include-expired"))
        );
        assert_eq!(
            line("GET", "/user/tokens/permission_groups", None).as_deref(),
            Some("user tokens permission-groups list")
        );
        assert_eq!(
            line("POST", "/user/tokens", Some("{}")).as_deref(),
            Some("user tokens create --body {}")
        );
        assert_eq!(
            line("DELETE", "/user/tokens/ab12", None).as_deref(),
            Some("user tokens delete ab12 --force")
        );
        // The token's own check needs the token itself, and an id is never a flag.
        for (method, path) in [
            ("GET", "/user/tokens/verify"),
            ("DELETE", "/user/tokens/--help"),
            ("DELETE", "/user/tokens/"),
            ("PUT", "/user/tokens/ab12"),
            ("GET", "/accounts/a/r2/buckets"),
        ] {
            assert_eq!(line(method, path, None), None, "{method} {path}");
        }
    }
}
