//! The clients of one run (spec §19.11). GitHub and Fly.io use the token of the environment.
//! Cloudflare uses `CLOUDFLARE_API_TOKEN` when it is set; else, when the files declare
//! `permissions`, a token for this run alone: `cf` makes it with the owner's sign-in and exactly the
//! declared permissions, and it is deleted at the end.

use super::agent_session;
use super::config::SyncFile;
use super::import::accounts_of;
use super::remote::service_client;
use crate::auth::{Secret, cloudflare_token};
use crate::cf::Cf;
use crate::cloudflare_write::{mint_policies, revoke_token};
use crate::error::HoistError;
use crate::http::{Fetched, Http, Service};
use crate::ops::secrets::rotate::verify_new;
use crate::timeutil::{format_rfc3339, now_secs};
use serde_json::{Value, json};
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::Path;

/// The name of every token made here.
const TOKEN: &str = "hoist sync (one run)";
/// Cloudflare ends the token by itself when hoist could not delete it.
const LIFETIME_SECS: i64 = 3600;
const ACCOUNT: &str = "com.cloudflare.api.account";
const ZONE: &str = "com.cloudflare.api.account.zone";

pub struct Clients {
    verbose: bool,
    write: bool,
    cf: Cf,
    accounts: BTreeSet<String>,
    permissions: BTreeSet<String>,
    session: OnceCell<Result<Session, String>>,
}

/// The token of this run.
struct Session {
    id: String,
    token: Secret,
    /// Token calls go through `cf`.
    cf: Http,
}

impl Clients {
    /// `dir`: where `cf` runs. `write: false` asks for the reading half of each permission only.
    pub fn new(files: &[&SyncFile], dir: &Path, write: bool, verbose: bool) -> Clients {
        // The folder of a new project does not exist yet.
        let real = dir
            .ancestors()
            .find(|d| d.is_dir())
            .unwrap_or(Path::new("."));
        Clients {
            verbose,
            write,
            cf: Cf { dir: real.into() },
            accounts: accounts_of(files),
            permissions: files
                .iter()
                .flat_map(|f| f.cloudflare.permissions.iter().cloned())
                .collect(),
            session: OnceCell::new(),
        }
    }

    pub fn get(&self, service: Service) -> Result<Http, HoistError> {
        if service != Service::Cloudflare || self.permissions.is_empty() {
            return service_client(service, self.verbose);
        }
        let first = self.session.get().is_none();
        let session = self.session.get_or_init(|| match cloudflare_token() {
            Ok(_) => Err(String::new()),
            Err(_) if agent_session() => Err(
                "agent session: hoist does not use the owner's Cloudflare sign-in; set \
                 CLOUDFLARE_API_TOKEN to a token that only reads"
                    .into(),
            ),
            Err(_) => self.start().map_err(|e| e.to_string()),
        });
        match session {
            Ok(s) => Ok(Http::new(service, s.token.clone())
                .verbose(self.verbose)
                .tokens_through(self.cf.clone())),
            Err(why) if why.is_empty() => {
                if first {
                    eprintln!(
                        "hoist: CLOUDFLARE_API_TOKEN is set, so hoist uses it and not the declared \
                         Cloudflare permissions; unset it to use your `cf` sign-in"
                    );
                }
                service_client(service, self.verbose)
            }
            Err(why) => Err(HoistError::Usage(why.clone())),
        }
    }

    fn start(&self) -> Result<Session, HoistError> {
        if self.accounts.is_empty() {
            return Err(HoistError::Usage(
                "no Cloudflare account: add `account` where the Cloudflare `permissions` are"
                    .into(),
            ));
        }
        let cf = Http::new(Service::Cloudflare, Secret::from(String::new()))
            .verbose(self.verbose)
            .tokens_through(self.cf.clone());
        let path = "/user/tokens/permission_groups";
        let groups = match cf.get_json(path)? {
            Fetched::Ok(v) => v["result"].as_array().cloned().unwrap_or_default(),
            Fetched::Forbidden(why) => {
                return Err(HoistError::Network(format!(
                    "Cloudflare refused GET {path} (403): {why}. Sign in again with all scopes: \
                     `cf auth login --force`"
                )));
            }
            Fetched::NotFound => Vec::new(),
        };
        let policies = policies(&groups, &self.permissions, &self.accounts, self.write)
            .map_err(HoistError::Usage)?;
        self.sweep(&cf);
        let until = format_rfc3339(now_secs() + LIFETIME_SECS);
        let next = "it ends by itself after an hour";
        let (id, token) = mint_policies(&cf, TOKEN, policies, Some(until), next)
            .map_err(|e| match e.to_string() {
                why if why.contains("(403)") => HoistError::Network(format!(
                    "{why}. hoist could not get a token with the declared permissions. Sign in again \
                     with all scopes: `cf auth login --force`. If that changes nothing, your \
                     Cloudflare user lacks one of the declared permissions, or the sign-in may not \
                     make tokens: then set CLOUDFLARE_API_TOKEN"
                )),
                _ => e,
            })?;
        let session = Session { id, token, cf };
        if let Err(why) = verify_new(&session.cf, &session.token) {
            session.end();
            return Err(HoistError::Network(why));
        }
        Ok(session)
    }

    /// Delete the tokens of runs that were interrupted, once they have ended: a user may have only
    /// 50. Best effort.
    fn sweep(&self, cf: &Http) {
        let Ok(Fetched::Ok(Value::Array(list))) =
            cf.get_all("/user/tokens?include_expired=true", None)
        else {
            return;
        };
        let now = format_rfc3339(now_secs());
        for t in list.iter().filter(|t| t["name"] == TOKEN) {
            let over = t["expires_on"].as_str().is_some_and(|at| at < now.as_str());
            if let (true, Some(id)) = (over, t["id"].as_str()) {
                let _ = revoke_token(cf, id);
            }
        }
    }
}

impl Session {
    fn end(&self) {
        if let Err(e) = revoke_token(&self.cf, &self.id) {
            eprintln!(
                "hoist: could not delete the Cloudflare token of this run ({e}); it ends by itself \
                 within an hour"
            );
        }
    }
}

impl Drop for Clients {
    fn drop(&mut self) {
        if let Some(Ok(session)) = self.session.get() {
            session.end();
        }
    }
}

/// The reading half of a permission.
fn reading(name: &str) -> Option<String> {
    let base = name.strip_suffix(" Write")?;
    Some(format!("{base} Read"))
}

/// The policies that give `wanted` on `accounts` and their zones.
fn policies(
    groups: &[Value],
    wanted: &BTreeSet<String>,
    accounts: &BTreeSet<String>,
    write: bool,
) -> Result<Value, String> {
    let named =
        |name: &str| -> Vec<&Value> { groups.iter().filter(|g| g["name"] == name).collect() };
    let (mut account, mut zone) = (BTreeSet::new(), BTreeSet::new());
    for name in wanted {
        let mut found = named(name);
        if found.is_empty() {
            return Err(format!(
                "Cloudflare has no permission `{name}`; `cf user tokens permission-groups list` \
                 shows all names"
            ));
        }
        if !write {
            found = match reading(name) {
                Some(read) => {
                    let found = named(&read);
                    if found.is_empty() {
                        eprintln!(
                            "hoist: Cloudflare has no `{read}`, so this run cannot read what \
                             `{name}` is for"
                        );
                    }
                    found
                }
                None if name.ends_with(" Read") => found,
                // Nothing to read with it.
                None => continue,
            };
        }
        let before = account.len() + zone.len();
        for g in &found {
            let Some(id) = g["id"].as_str() else { continue };
            let scopes = g["scopes"].as_array();
            let has = |s: &str| scopes.is_some_and(|all| all.iter().any(|x| x == s));
            if has(ACCOUNT) {
                account.insert(id);
            }
            if has(ZONE) {
                zone.insert(id);
            }
        }
        if !found.is_empty() && account.len() + zone.len() == before {
            return Err(format!(
                "the Cloudflare permission `{name}` is not one of an account or its zones, so hoist \
                 cannot use it"
            ));
        }
    }
    let ids =
        |all: BTreeSet<&str>| -> Vec<Value> { all.iter().map(|id| json!({ "id": id })).collect() };
    let resources = |of: Value| -> Value {
        let each = accounts
            .iter()
            .map(|a| (format!("{ACCOUNT}.{a}"), of.clone()));
        Value::Object(each.collect())
    };
    let mut out = Vec::new();
    for (all, of) in [
        (account, json!("*")),
        (zone, json!({ format!("{ZONE}.*"): "*" })),
    ] {
        if !all.is_empty() {
            out.push(json!({
                "effect": "allow",
                "resources": resources(of),
                "permission_groups": ids(all),
            }));
        }
    }
    match out.is_empty() {
        true => Err("the declared Cloudflare `permissions` give nothing to read".into()),
        false => Ok(Value::Array(out)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_plan_reads_and_an_apply_gets_what_is_declared() {
        let groups = [
            json!({"id": "pr", "name": "Pages Read", "scopes": [ACCOUNT]}),
            json!({"id": "pw", "name": "Pages Write", "scopes": [ACCOUNT]}),
            json!({"id": "zr", "name": "Zone Read", "scopes": [ZONE]}),
            json!({"id": "cp", "name": "Cache Purge", "scopes": [ZONE]}),
            json!({"id": "u", "name": "API Tokens Write", "scopes": ["com.cloudflare.api.user"]}),
        ];
        let accounts = all(&["a", "b"]);
        let wanted = all(&["Pages Write", "Zone Read", "Cache Purge"]);
        let get = |wanted: &BTreeSet<String>, write| policies(&groups, wanted, &accounts, write);
        let read = get(&wanted, false).unwrap();
        assert_eq!(
            read,
            json!([
                {
                    "effect": "allow",
                    "resources": {
                        "com.cloudflare.api.account.a": "*",
                        "com.cloudflare.api.account.b": "*",
                    },
                    "permission_groups": [{"id": "pr"}],
                },
                {
                    "effect": "allow",
                    "resources": {
                        "com.cloudflare.api.account.a": {"com.cloudflare.api.account.zone.*": "*"},
                        "com.cloudflare.api.account.b": {"com.cloudflare.api.account.zone.*": "*"},
                    },
                    "permission_groups": [{"id": "zr"}],
                },
            ])
        );
        let write = get(&wanted, true).unwrap();
        assert_eq!(write[0]["permission_groups"], json!([{"id": "pw"}]));
        assert_eq!(
            write[1]["permission_groups"],
            json!([{"id": "cp"}, {"id": "zr"}])
        );
        for (name, why) in [
            ("Pages Wrte", "no permission `Pages Wrte`"),
            ("API Tokens Write", "not one of an account"),
        ] {
            let e = get(&all(&[name]), true).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(get(&all(&["Cache Purge"]), false).is_err());
    }
}
