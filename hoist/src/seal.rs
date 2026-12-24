//! GitHub Actions secrets: a value reaches GitHub only as a libsodium sealed box (spec §6).
//! No plaintext, key bytes or key material is ever printed or put in an error.

use crate::auth::Secret;
use crate::desired::Desired;
use crate::error::HoistError;
use crate::http::{Fetched, Http, HttpError, Method, seg};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crypto_box::PublicKey;
use crypto_box::aead::OsRng;
use serde_json::{Value, json};
use std::fmt;

const BAD_KEY: &str = "GitHub returned an invalid repository public key";

/// Where a failed write left a secret's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Stored nowhere: the first write was definitely refused.
    Refused,
    /// It may be stored: a write got no clear answer. No name or place is known to hold it.
    Ambiguous,
    /// Some names or places hold it, others do not (or may not).
    Partial,
    /// Stored, but not live yet (a staged Fly secret whose deploy failed).
    Staged,
}

/// A failed secret write. A new credential may be revoked only on [`Outcome::Refused`]: in any
/// other case something may use it.
#[derive(Debug)]
pub struct StoreError {
    pub error: HoistError,
    pub outcome: Outcome,
    /// The names or places that hold the value, in write order.
    pub written: Vec<String>,
    /// The name or place whose write failed; it may hold the value too when `unclear`.
    pub failed: String,
    pub unclear: bool,
}

impl StoreError {
    /// One failed write of `failed`: `ambiguous` says whether it may have landed.
    pub fn one(error: HoistError, ambiguous: bool, failed: &str) -> StoreError {
        StoreError {
            error,
            outcome: if ambiguous {
                Outcome::Ambiguous
            } else {
                Outcome::Refused
            },
            written: Vec::new(),
            failed: failed.to_string(),
            unclear: ambiguous,
        }
    }

    /// The same failure after `written` already took the value.
    pub fn after(mut self, written: Vec<String>) -> StoreError {
        if !written.is_empty() {
            self.outcome = Outcome::Partial;
            self.written = written;
        }
        self
    }

    /// Whether the value may be stored somewhere, so its credential must be kept.
    pub fn may_be_stored(&self) -> bool {
        self.outcome != Outcome::Refused
    }

    /// Where the value is or may be, e.g. `is stored in a, b; may be stored in c`.
    pub fn whereabouts(&self) -> String {
        let mut out = Vec::new();
        if !self.written.is_empty() {
            out.push(format!("is stored in {}", self.written.join(", ")));
        }
        if self.unclear {
            out.push(format!("may be stored in {}", self.failed));
        } else if self.outcome == Outcome::Staged {
            out.push(format!("is staged in {}", self.failed));
        } else {
            out.push(format!("is not in {}", self.failed));
        }
        out.join("; ")
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for HoistError {
    fn from(e: StoreError) -> HoistError {
        e.error
    }
}

/// Seal `value` for the repository public key (standard base64, 32 bytes). Returns the
/// base64 sealed box.
pub fn seal(public_key_b64: &str, value: &Secret) -> Result<String, HoistError> {
    let bytes = STANDARD
        .decode(public_key_b64.trim())
        .map_err(|_| HoistError::Network(BAD_KEY.into()))?;
    let raw: [u8; 32] = bytes
        .try_into()
        .map_err(|_| HoistError::Network(BAD_KEY.into()))?;
    let key = PublicKey::from(raw);
    let sealed = key
        .seal(&mut OsRng, value.expose().as_bytes())
        .map_err(|_| HoistError::Network("could not seal the secret value".into()))?;
    Ok(STANDARD.encode(sealed))
}

struct RepoKey {
    key_id: String,
    key: String,
}

/// The public key of a secrets endpoint `base`: `/repos/o/r/actions` (the repository's) or
/// `/repos/o/r/environments/e` (an environment's), `what` naming it in errors.
fn fetch_key(http: &Http, base: &str, what: &str) -> Result<RepoKey, HoistError> {
    let path = format!("{base}/secrets/public-key");
    match http.get_json(&path)? {
        Fetched::Ok(v) => {
            let field = |name: &str| v.get(name).and_then(Value::as_str).map(str::to_string);
            match (field("key_id"), field("key")) {
                (Some(key_id), Some(key)) => Ok(RepoKey { key_id, key }),
                _ => Err(HoistError::Network(BAD_KEY.into())),
            }
        }
        Fetched::NotFound => Err(HoistError::Network(format!(
            "GitHub has no Actions public key for {what} (404); check that it exists and the \
             token can see it"
        ))),
        Fetched::Forbidden(msg) => Err(HoistError::Network(format!(
            "GitHub refused GET {path} (403): {msg}. The token needs Secrets write access"
        ))),
    }
}

/// Create or update the repository Actions secret `name` with `value`, sealed. A 422 means
/// the key rotated: the key is re-read once and the write retried; a second 422 is an error.
pub fn put_secret(http: &Http, d: &Desired, name: &str, value: &Secret) -> Result<(), HoistError> {
    let repo = format!("/repos/{}/{}", seg(&d.repo.owner), seg(&d.repo.name));
    let what = format!("{}/{}", d.repo.owner, d.repo.name);
    put_at(http, &format!("{repo}/actions"), &what, name, value).map_err(HoistError::from)
}

/// Create or update the repository Actions secret `name` of `owner/name` with `value`, sealed
/// (no `Desired` needed: `system.toml` storages name their repo).
pub fn put_repo_secret(
    http: &Http,
    (owner, name): (&str, &str),
    key: &str,
    value: &Secret,
) -> Result<(), StoreError> {
    let base = format!("/repos/{}/{}/actions", seg(owner), seg(name));
    put_at(http, &base, &format!("{owner}/{name}"), key, value)
}

/// `name` where `secret_scope` keeps it: every environment of the jobs that read it, else
/// the repository. In environment scope it is never written to the repository.
pub fn put_home(http: &Http, d: &Desired, name: &str, value: &Secret) -> Result<(), HoistError> {
    put_home_partial(http, d, name, value).map_err(HoistError::from)
}

/// As `put_home`; the error says which environments hold, or may hold, the value, so a caller
/// never takes back a value that one of them now holds.
pub fn put_home_partial(
    http: &Http,
    d: &Desired,
    name: &str,
    value: &Secret,
) -> Result<(), StoreError> {
    let at = (d.repo.owner.as_str(), d.repo.name.as_str());
    if !d.github.env_scope {
        return put_repo_secret(http, at, name, value);
    }
    let homes = d.homes(name);
    if homes.is_empty() {
        let why = format!(
            "secret_scope = \"environment\": no workflow job with an `environment:` reads {name}, \
             so it has no environment to go to (and is never a repository secret)"
        );
        return Err(StoreError::one(HoistError::Usage(why), false, name));
    }
    let mut written = Vec::new();
    for env in homes {
        match put_env_secret(http, at, env, name, value) {
            Ok(()) => written.push(format!("environment {env}")),
            Err(err) => return Err(err.after(written)),
        }
    }
    Ok(())
}

/// The same for environment `env` of `owner/name`: what each consumer's `SOPS_AGE_KEY` is.
pub fn put_env_secret(
    http: &Http,
    (owner, name): (&str, &str),
    env: &str,
    secret: &str,
    value: &Secret,
) -> Result<(), StoreError> {
    let base = format!(
        "/repos/{}/{}/environments/{}",
        seg(owner),
        seg(name),
        seg(env)
    );
    put_at(
        http,
        &base,
        &format!("environment {env} of {owner}/{name}"),
        secret,
        value,
    )
}

fn put_at(
    http: &Http,
    base: &str,
    what: &str,
    name: &str,
    value: &Secret,
) -> Result<(), StoreError> {
    let path = format!("{base}/secrets/{}", seg(name));
    // Set once any attempt may have landed: a later refusal does not undo it.
    let mut ambiguous = false;
    let failed = |err: HoistError, ambiguous: bool| StoreError::one(err, ambiguous, what);
    for attempt in 1..=2 {
        let key = fetch_key(http, base, what).map_err(|e| failed(e, ambiguous))?;
        let body = json!({
            "encrypted_value": seal(&key.key, value).map_err(|e| failed(e, ambiguous))?,
            "key_id": key.key_id,
        });
        let Err(err) = http.send_json(Method::Put, &path, Some(&body)) else {
            return Ok(());
        };
        ambiguous |= err.is_ambiguous();
        let err = match err {
            HttpError::Rejected { status: 422, .. } if attempt == 1 => continue,
            HttpError::Rejected {
                status: 422,
                message,
                ..
            } => HoistError::Network(format!(
                "GitHub rejected secret {name} twice (422) after re-reading the public key of \
                 {what}: {message}"
            )),
            err => err.into(),
        };
        return Err(failed(err, ambiguous));
    }
    unreachable!("the loop returns on both attempts")
}
