//! Delivery of the R2 token's credentials (spec §6.2): `--secrets-to gh-env:<env>`,
//! `--secrets-to fly:<app>` or `--emit-secrets`. The credentials are four `NAME=value` lines;
//! they go to one sink and nowhere else (never a file, argv, log or report). If delivery fails
//! after the mint, the new token is revoked, unless the sink may hold some of them.

use crate::auth::Secret;
use crate::cloudflare_write::revoke_token;
use crate::desired::Desired;
use crate::error::HoistError;
use crate::fly::{fly_command, store_secrets, valid_app};
use crate::http::{Fetched, Http, seg};
use crate::r2::{self, R2Change};
use crate::report::HumanStep;
use crate::seal::{Outcome, StoreError, put_env_secret};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The apply flags that choose the sink, and the facts the refusals need.
#[derive(Debug, Clone, Default)]
pub struct SinkOpts {
    /// `--secrets-to`: `gh-env:<env>` or `fly:<app>`.
    pub secrets_to: Option<String>,
    /// `--emit-secrets`.
    pub emit: bool,
    /// `--json`.
    pub json: bool,
    /// Stdout is not a pipe (a terminal, or a file): `--emit-secrets` is refused.
    pub tty: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sink {
    GhEnv(String),
    Fly(String),
    Emit,
}

const SINKS: &str =
    "`--secrets-to gh-env:<environment>`, `--secrets-to fly:<app>` or `--emit-secrets`";

impl SinkOpts {
    /// The chosen sink, or `None` when no flag is given. Refuses both flags, a bad sink,
    /// `--emit-secrets` to a terminal and `--emit-secrets` with `--json`.
    pub fn parse(&self) -> Result<Option<Sink>, HoistError> {
        let usage = |m: String| Err(HoistError::Usage(m));
        match (&self.secrets_to, self.emit) {
            (Some(_), true) => usage(format!(
                "give exactly one of --secrets-to and --emit-secrets for the R2 credentials: {SINKS}"
            )),
            (None, false) => Ok(None),
            (None, true) if self.json => usage(
                "--emit-secrets prints the credentials on stdout, which --json keeps for the \
                 report; drop --json"
                    .into(),
            ),
            (None, true) if self.tty => usage(
                "--emit-secrets refuses a terminal or a file, so the credentials do not land \
                 in your scrollback or on disk; pipe stdout (`hoist apply --emit-secrets | ...`)"
                    .into(),
            ),
            (None, true) => Ok(Some(Sink::Emit)),
            (Some(spec), false) => match spec.split_once(':') {
                Some(("gh-env", env)) if !env.is_empty() && !env.chars().any(char::is_control) => {
                    Ok(Some(Sink::GhEnv(env.to_string())))
                }
                Some(("fly", app)) if valid_app(app) => Ok(Some(Sink::Fly(app.to_string()))),
                _ => usage(format!(
                    "--secrets-to `{spec}` is not a sink: use `gh-env:<environment>` or \
                     `fly:<app>` (an app name is letters, digits, `.`, `_` and `-`)"
                )),
            },
        }
    }
}

/// Checks before any write: `fly version` runs; the GitHub environment exists.
pub fn preflight(
    sink: &Sink,
    d: &Desired,
    gh: Option<&Http>,
    dir: &Path,
) -> Result<(), HoistError> {
    match sink {
        Sink::Emit => Ok(()),
        Sink::Fly(_) => {
            let ran = fly_command(&["version"], dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match ran {
                Ok(s) if s.success() => Ok(()),
                Ok(s) => Err(HoistError::Usage(format!(
                    "`fly version` failed ({s}); install flyctl or point HOIST_FLY at it"
                ))),
                Err(e) => Err(HoistError::Usage(format!(
                    "could not run `fly version`: {e}; install flyctl or point HOIST_FLY at it"
                ))),
            }
        }
        Sink::GhEnv(env) => {
            let gh = gh.ok_or_else(|| {
                HoistError::Usage("--secrets-to gh-env needs a GitHub client".into())
            })?;
            let path = format!(
                "/repos/{}/{}/environments/{}",
                seg(&d.repo.owner),
                seg(&d.repo.name),
                seg(env)
            );
            match gh.get_json(&path)? {
                Fetched::Ok(_) => Ok(()),
                Fetched::NotFound => Err(HoistError::Usage(format!(
                    "GitHub environment `{env}` of {}/{} does not exist; create it first (a \
                     workflow job with `environment: {env}`, then `hoist apply`), or pick \
                     another sink",
                    d.repo.owner, d.repo.name
                ))),
                Fetched::Forbidden(why) => Err(HoistError::Usage(format!(
                    "cannot read GitHub environment `{env}` (403: {why}); the token needs \
                     Environments and Secrets write on the repo"
                ))),
            }
        }
    }
}

/// What the R2 writes need that the preflight resolved.
pub struct R2Run<'a> {
    /// Permission group ids of the bucket token.
    pub groups: Vec<String>,
    /// Set only when the token is minted in this run.
    pub sink: Option<Sink>,
    /// The GitHub client for `gh-env`.
    pub gh: Option<&'a Http>,
    /// The repo dir (`-C`): where `fly` runs.
    pub dir: PathBuf,
    /// Human steps a failed write leaves behind (a token that could not be revoked).
    pub left_over: RefCell<Vec<HumanStep>>,
}

impl R2Run<'_> {
    pub fn take_left_over(&self) -> Vec<HumanStep> {
        self.left_over.take()
    }

    pub fn execute(&self, cf: &Http, d: &Desired, change: &R2Change) -> Result<(), HoistError> {
        match change {
            R2Change::Bucket { bucket } => {
                Ok(r2::create_bucket(cf, r2::account(d)?, bucket, None)?)
            }
            R2Change::Lifecycle { bucket, rule } => {
                r2::write_lifecycle(cf, r2::account(d)?, bucket, rule)
            }
            R2Change::Cors { bucket, rule } => r2::write_cors(cf, r2::account(d)?, bucket, rule),
            R2Change::Token { name, bucket } => {
                if self.sink.is_none() {
                    return Err(HoistError::Usage("R2 token was not prepared".into()));
                }
                let (id, value) = r2::mint_token(cf, r2::account(d)?, name, bucket, &self.groups)?;
                let creds = r2::credentials(r2::account(d)?, bucket, &id, &value);
                drop(value);
                match self.deliver(d, &creds) {
                    Ok(()) => Ok(()),
                    Err(err) if err.may_be_stored() => Err(self.kept(name, &err)),
                    Err(err) => Err(match revoke_token(cf, &id) {
                        Ok(()) => HoistError::Network(format!(
                            "{err}. The new token {name} was revoked; apply again once the \
                             destination works"
                        )),
                        Err(_) => {
                            self.left_over.borrow_mut().push(HumanStep {
                                id: "cloudflare:revoke".into(),
                                title: format!(
                                    "delete the API token named {name} in the Cloudflare \
                                     dashboard (My Profile, API Tokens); hoist could not revoke it"
                                ),
                                url: "https://dash.cloudflare.com/profile/api-tokens".into(),
                                status: "pending".into(),
                            });
                            HoistError::Network(format!(
                                "{err}. The new token {name} could not be revoked; delete it by \
                                 hand in the Cloudflare dashboard (My Profile, API Tokens)"
                            ))
                        }
                    }),
                }
            }
        }
    }

    /// The sink holds the new credentials, or may: the token stays, and a human step says how to
    /// finish. The token is named, never its id (that is the access key id).
    fn kept(&self, name: &str, err: &StoreError) -> HoistError {
        let next = match (err.outcome, self.sink.as_ref()) {
            (Outcome::Staged, Some(Sink::Fly(app))) => format!(
                "the credentials of the new token {name} are stored: run `fly secrets deploy -a \
                 {app}` so the machines use them"
            ),
            (_, sink) => {
                let flag = match sink {
                    Some(Sink::Fly(app)) => format!("--secrets-to fly:{app}"),
                    Some(Sink::GhEnv(env)) => format!("--secrets-to gh-env:{env}"),
                    Some(Sink::Emit) | None => "--emit-secrets".into(),
                };
                format!(
                    "the new token {name} {}: check the destination; if a value is missing, \
                     delete the token with that name in the Cloudflare dashboard (My Profile, API \
                     Tokens) and run `hoist apply {flag}` again, which mints a new one (while the \
                     token exists, apply delivers nothing)",
                    err.whereabouts()
                )
            }
        };
        self.left_over.borrow_mut().push(HumanStep {
            id: "cloudflare:r2-token-kept".into(),
            title: next.clone(),
            url: "https://dash.cloudflare.com/profile/api-tokens".into(),
            status: "pending".into(),
        });
        HoistError::Network(format!("{err}. The new token was not revoked: {next}"))
    }

    fn deliver(&self, d: &Desired, creds: &[(&'static str, Secret)]) -> Result<(), StoreError> {
        match self.sink.as_ref().expect("checked before the mint") {
            Sink::Emit => emit(&mut std::io::stdout().lock(), creds),
            Sink::Fly(app) => {
                let pairs: Vec<(&str, &Secret)> = creds.iter().map(|(n, v)| (*n, v)).collect();
                store_secrets(app, &self.dir, &pairs)
            }
            Sink::GhEnv(env) => {
                let gh = self.gh.ok_or_else(|| {
                    let why = "--secrets-to gh-env needs a GitHub client";
                    StoreError::one(HoistError::Usage(why.into()), false, env)
                })?;
                let mut written: Vec<String> = Vec::new();
                for (name, value) in creds {
                    let at = (d.repo.owner.as_str(), d.repo.name.as_str());
                    if let Err(e) = put_env_secret(gh, at, env, name, value) {
                        let failed = format!("{name} (environment `{env}`)");
                        return Err(StoreError { failed, ..e }.after(written));
                    }
                    written.push(format!("{name} (environment `{env}`)"));
                }
                Ok(())
            }
        }
    }
}

/// The credential lines to `out`. Once a line went out, the reader may have stored it.
fn emit(out: &mut impl Write, creds: &[(&'static str, Secret)]) -> Result<(), StoreError> {
    let failed = |e: std::io::Error, sent: bool| {
        let why = HoistError::Io(format!("cannot write to stdout: {e}"));
        StoreError::one(why, sent, "what reads stdout")
    };
    for (n, (name, value)) in creds.iter().enumerate() {
        writeln!(out, "{name}={}", value.expose()).map_err(|e| failed(e, n > 0))?;
    }
    out.flush().map_err(|e| failed(e, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pipe whose reader leaves after `lines` lines.
    struct Leaves {
        lines: usize,
        got: Vec<u8>,
    }

    impl Write for Leaves {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.got.iter().filter(|b| **b == b'\n').count() >= self.lines {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.got.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn emitted_lines_that_went_out_may_be_stored() {
        let creds = [
            ("A", Secret::from("canary-a".to_string())),
            ("B", Secret::from("canary-b".to_string())),
        ];
        let to = |lines| {
            let got = Vec::new();
            emit(&mut Leaves { lines, got }, &creds)
        };
        assert!(to(2).is_ok());
        let partial = to(1).unwrap_err();
        assert!(partial.may_be_stored());
        assert!(!partial.to_string().contains("canary"));
        assert!(!to(0).unwrap_err().may_be_stored(), "nothing went out");
    }
}
