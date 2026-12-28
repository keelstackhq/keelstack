//! The adapters of `hoist sync` (spec §19.5): what each provider says about the secrets of a
//! place, and writing them. No provider gives a value back, only names and at most a marker.

use super::config::Place;
use crate::auth::{Secret, cloudflare_token, fly_token, github_token};
use crate::error::HoistError;
use crate::http::{Fetched, Http, HttpError, Method, Service, seg};
use crate::seal::{put_env_secret, put_repo_secret};
use crate::secrets::consumer::{Protection, protection};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Cloudflare's limit of changes in one bulk request.
const WORKER_BATCH: usize = 100;

/// One secret as its provider lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Live {
    /// Changes when anyone writes the secret; `None` when the provider tells nothing.
    pub marker: Option<String>,
    /// Pages: a plain-text variable with this name.
    pub plain: bool,
}

pub type Listing = BTreeMap<String, Live>;

/// What a read of one place found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Listed(Listing),
    /// The place does not exist: the reason, with the fix.
    Absent(String),
    /// It must not hold a secret: the reason, with the fix.
    Blocked(String),
    /// No access or no answer.
    Unknown(String),
}

/// One change of a place: `Some` sets the secret, `None` deletes it.
pub type Changes<'a> = [(&'a str, Option<&'a Secret>)];

/// A write that did not surely work. `maybe`: it may have been written all the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub why: String,
    pub maybe: bool,
}

/// The outcome of each change, in order.
pub type Done = Vec<Result<(), Failure>>;

pub fn client(place: &Place, verbose: bool) -> Result<Http, HoistError> {
    let service = match place {
        Place::Github { .. } => Service::Github,
        Place::Worker { .. } | Place::Pages { .. } => Service::Cloudflare,
        Place::Fly { .. } => Service::Fly,
    };
    service_client(service, verbose)
}

/// A client of one of the three providers, with the token of the environment.
pub fn service_client(service: Service, verbose: bool) -> Result<Http, HoistError> {
    let token = match service {
        Service::Github => github_token()?,
        Service::Cloudflare => cloudflare_token()?,
        _ => fly_token()?,
    };
    Ok(Http::new(service, token).verbose(verbose))
}

fn worker_path(account: &str, name: &str) -> String {
    format!("/accounts/{}/workers/scripts/{}", seg(account), seg(name))
}

fn pages_path(account: &str, project: &str) -> String {
    format!("/accounts/{}/pages/projects/{}", seg(account), seg(project))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `{name, <marker>}` objects as a listing; anything else is not a list of secrets.
fn listed(all: Option<&Value>, marker: Option<&str>) -> Option<Listing> {
    all?.as_array()?
        .iter()
        .map(|s| {
            let live = Live {
                marker: marker.and_then(|m| text(s, m)),
                plain: false,
            };
            Some((text(s, "name")?, live))
        })
        .collect()
}

fn no_repo(repo: &str) -> String {
    format!("{repo} does not exist or the token cannot see it")
}

fn odd() -> Found {
    Found::Unknown("the provider's answer is not a list of secrets".into())
}

/// [`list`] of a place that may hold secrets. GET only. Errors are data: another place of the file
/// may still be readable.
pub fn read(http: &Http, place: &Place) -> Found {
    if let Place::Github {
        owner,
        name,
        allow_unknown_plan,
        ..
    } = place
    {
        let repo = format!("{owner}/{name}");
        match protection(http, &repo) {
            // Whether any branch could read the secrets is unknown: never write (D-032).
            Err(got) => return failed(got, no_repo(&repo)),
            Ok(Protection::FreePrivate) => {
                return Found::Blocked(format!(
                    "{repo} is a private repo on GitHub Free: a workflow on any branch could read \
                     its secrets (D-032); keep them out of GitHub"
                ));
            }
            Ok(Protection::UnknownPlan) if !allow_unknown_plan => {
                return Found::Blocked(format!(
                    "{repo} is private and this token cannot see its owner's plan; on GitHub Free \
                     any branch could read the secrets (D-032). If it is not on Free, add \
                     `allow_unknown_plan = true` to the target"
                ));
            }
            _ => {}
        }
    }
    list(http, place)
}

/// The variables of one environment of a Pages project, as its API object has them.
pub fn pages_listing(project: &Value, environment: &str) -> Listing {
    let vars = &project["deployment_configs"][environment]["env_vars"];
    let vars = vars.as_object().into_iter().flatten();
    vars.filter(|(_, var)| !var.is_null())
        .map(|(name, var)| {
            let live = Live {
                marker: None,
                plain: var["type"] != "secret_text",
            };
            (name.clone(), live)
        })
        .collect()
}

/// The secret names a place holds, whether or not it should hold any. GET only.
pub fn list(http: &Http, place: &Place) -> Found {
    let found = |l: Option<Listing>| l.map_or_else(odd, Found::Listed);
    match place {
        Place::Github {
            owner,
            name,
            environment,
            ..
        } => {
            let repo = format!("{owner}/{name}");
            let base = format!("/repos/{}/{}", seg(owner), seg(name));
            let (path, absent) = match environment {
                Some(e) => (
                    format!("{base}/environments/{}/secrets", seg(e)),
                    format!(
                        "{repo} has no environment `{e}` (or the token cannot see it); `hoist apply` makes the ones its workflows use"
                    ),
                ),
                None => (format!("{base}/actions/secrets"), no_repo(&repo)),
            };
            match http.get_all(&path, Some("secrets")) {
                Ok(Fetched::Ok(v)) => found(listed(Some(&v), Some("updated_at"))),
                other => failed(other, absent),
            }
        }
        Place::Worker { account, name } => {
            match http.get_json(&format!("{}/secrets", worker_path(account, name))) {
                Ok(Fetched::Ok(v)) => found(listed(v.get("result"), None)),
                other => failed(
                    other,
                    format!(
                        "there is no Worker `{name}` in this account yet; deploy it, then run `hoist sync apply` again"
                    ),
                ),
            }
        }
        Place::Pages {
            account,
            project,
            environment,
        } => match http.get_json(&pages_path(account, project)) {
            Ok(Fetched::Ok(v)) if !v["result"].is_object() => odd(),
            Ok(Fetched::Ok(v)) => Found::Listed(pages_listing(&v["result"], environment)),
            other => failed(
                other,
                format!(
                    "there is no Pages project `{project}` in this account; add a [[resource]] of type `cloudflare-pages-project`"
                ),
            ),
        },
        Place::Fly { app, .. } => match http.get_json(&format!("/apps/{}/secrets", seg(app))) {
            // An app without secrets may answer `null`.
            Ok(Fetched::Ok(v)) if v.get("secrets").is_some_and(Value::is_null) => {
                Found::Listed(Listing::new())
            }
            Ok(Fetched::Ok(v)) => found(listed(v.get("secrets"), Some("digest"))),
            other => failed(
                other,
                format!(
                    "there is no Fly app `{app}` this token can see; add a [[resource]] of type `fly-app`"
                ),
            ),
        },
    }
}

fn failed(got: Result<Fetched, HttpError>, absent: String) -> Found {
    match got {
        Ok(Fetched::NotFound) => Found::Absent(absent),
        Ok(Fetched::Forbidden(why)) => Found::Unknown(format!("cannot be read: {why}")),
        Ok(Fetched::Ok(_)) => Found::Unknown("unexpected answer".into()),
        Err(e) => Found::Unknown(format!("cannot be read: {e}")),
    }
}

/// Write `changes`, as few requests as the provider allows, and say per name how it went. After a
/// failed request the rest is not tried.
pub fn write(http: &Http, place: &Place, changes: &Changes) -> Done {
    match place {
        Place::Github {
            owner,
            name,
            environment,
            ..
        } => {
            let one = |secret: &str, value: Option<&Secret>| -> Result<(), Failure> {
                let at = (owner.as_str(), name.as_str());
                let Some(value) = value else {
                    let base = format!("/repos/{}/{}", seg(owner), seg(name));
                    let home = match environment {
                        Some(e) => format!("{base}/environments/{}", seg(e)),
                        None => format!("{base}/actions"),
                    };
                    let path = format!("{home}/secrets/{}", seg(secret));
                    return http.delete(&path).map(|_| ()).map_err(refused);
                };
                match environment {
                    Some(e) => put_env_secret(http, at, e, secret, value),
                    None => put_repo_secret(http, at, secret, value),
                }
                .map_err(|e| Failure {
                    why: e.to_string(),
                    maybe: e.may_be_stored(),
                })
            };
            each(changes, 1, |c| one(c[0].0, c[0].1))
        }
        Place::Worker { account, name } => {
            let path = format!("{}/secrets-bulk", worker_path(account, name));
            each(changes, WORKER_BATCH, |c| {
                let secrets = values(
                    c,
                    |name, v| json!({ "name": name, "type": "secret_text", "text": v }),
                );
                send(http, Method::Patch, &path, json!({ "secrets": secrets }))
            })
        }
        Place::Pages {
            account,
            project,
            environment,
        } => each(changes, usize::MAX, |c| {
            let vars = values(c, |_, v| json!({ "type": "secret_text", "value": v }));
            let body = json!({ "deployment_configs": { environment: { "env_vars": vars } } });
            send(http, Method::Patch, &pages_path(account, project), body)
        }),
        Place::Fly { app, .. } => each(changes, usize::MAX, |c| {
            let body = json!({ "values": values(c, |_, v| json!(v)) });
            let path = format!("/apps/{}/secrets", seg(app));
            send(http, Method::Post, &path, body)
        }),
    }
}

fn refused(e: HttpError) -> Failure {
    Failure {
        why: e.to_string(),
        maybe: e.is_ambiguous(),
    }
}

fn send(http: &Http, method: Method, path: &str, body: Value) -> Result<(), Failure> {
    http.send_json(method, path, Some(&body))
        .map(|_| ())
        .map_err(refused)
}

/// `null` deletes at every provider with a bulk request.
fn values(changes: &Changes, set: impl Fn(&str, &str) -> Value) -> Value {
    let all: Map<String, Value> = changes
        .iter()
        .map(|(name, v)| {
            let v = v.map_or(Value::Null, |v| set(name, v.expose()));
            (name.to_string(), v)
        })
        .collect();
    Value::Object(all)
}

fn each(changes: &Changes, size: usize, send: impl Fn(&Changes) -> Result<(), Failure>) -> Done {
    let mut out = Done::new();
    let mut stopped = false;
    for batch in changes.chunks(size) {
        let done = match stopped {
            true => Err(Failure {
                why: "not tried: an earlier write of this target failed".into(),
                maybe: false,
            }),
            false => send(batch).map_err(|f| {
                // A provider could quote what it refused.
                let values = batch.iter().filter_map(|(_, v)| *v);
                let hide: Vec<&str> = values.map(Secret::expose).collect();
                Failure {
                    why: crate::fly::one_line(&f.why, &hide),
                    ..f
                }
            }),
        };
        stopped |= done.is_err();
        out.extend(batch.iter().map(|_| done.clone()));
    }
    out
}
