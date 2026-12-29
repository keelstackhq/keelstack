//! The `[[resource]]`s of `sync.toml` (spec §19.7): what must exist at Cloudflare and Fly.io before
//! the secrets can go there. hoist makes what is missing and keeps an R2 bucket's own rules as
//! declared. It never deletes a resource.

use super::config::{FILE, SecretRef};
use super::{Values, remote};
use crate::auth::Secret;
use crate::cloudflare_write::revoke_token;
use crate::error::HoistError;
use crate::http::{Fetched, Http, HttpError, Method, Service, seg};
use crate::r2::{self, DesiredR2};
use crate::report::{Action, Item};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `settings`: its lifecycle and CORS rules (none set: left alone).
    R2 {
        settings: Box<DesiredR2>,
        credentials: Option<Credentials>,
    },
    Kv,
    D1,
    Queue,
    /// `branch`: the production branch; unset: `main` when created, else left alone.
    Pages {
        branch: Option<String>,
    },
    FlyApp {
        org: String,
    },
}

/// Where the S3 access key of an R2 bucket is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub store: String,
    /// The keys are `<prefix>_ACCESS_KEY_ID` and so on.
    pub prefix: String,
}

impl Credentials {
    /// The store keys, in the order of [`r2::credentials`] but with the secret last: a store that
    /// fails half way then lacks it, and the next plan says so.
    pub fn keys(&self) -> [String; 5] {
        [
            "ACCOUNT_ID",
            "BUCKET",
            "ENDPOINT",
            "ACCESS_KEY_ID",
            "SECRET_ACCESS_KEY",
        ]
        .map(|k| format!("{}_{k}", self.prefix))
    }

    pub fn refs(&self) -> impl Iterator<Item = (String, String)> {
        self.keys().map(|k| (self.store.clone(), k)).into_iter()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    pub kind: Kind,
    /// Empty for Fly.io.
    pub account: String,
    pub name: String,
    /// Where to create it: a hint, used once.
    pub location: Option<String>,
}

/// A resource with what its provider said.
pub struct Made<'a> {
    pub resource: &'a Resource,
    pub http: Option<Http>,
    pub items: Vec<Item>,
}

impl Resource {
    pub fn type_name(&self) -> &'static str {
        match self.kind {
            Kind::R2 { .. } => "cloudflare-r2",
            Kind::Kv => "cloudflare-kv",
            Kind::D1 => "cloudflare-d1",
            Kind::Queue => "cloudflare-queue",
            Kind::Pages { .. } => "cloudflare-pages-project",
            Kind::FlyApp { .. } => "fly-app",
        }
    }

    /// The id `--target` takes, e.g. `cloudflare-r2/uploads`.
    pub fn id(&self) -> String {
        format!("{}/{}", self.type_name(), self.name)
    }

    /// Unique in a file.
    pub fn unique(&self) -> String {
        format!("{}@{}", self.id(), self.account)
    }

    pub fn picked_by(&self, want: &str) -> bool {
        let kind = self.type_name();
        want == self.id()
            || want == kind
            || (want == "cloudflare" && kind.starts_with("cloudflare-"))
    }

    pub fn credentials(&self) -> Option<&Credentials> {
        match &self.kind {
            Kind::R2 { credentials, .. } => credentials.as_ref(),
            _ => None,
        }
    }

    pub fn service(&self) -> Service {
        match self.kind {
            Kind::FlyApp { .. } => Service::Fly,
            _ => Service::Cloudflare,
        }
    }

    /// Whether the target `place` exists once this does.
    pub fn brings(&self, place: &super::Place) -> bool {
        match (&self.kind, place) {
            (Kind::FlyApp { .. }, super::Place::Fly { app, .. }) => *app == self.name,
            (
                Kind::Pages { .. },
                super::Place::Pages {
                    account, project, ..
                },
            ) => *project == self.name && *account == self.account,
            _ => false,
        }
    }

    fn item_kind(&self) -> (&'static str, &'static str) {
        match self.kind {
            Kind::R2 { .. } => ("cloudflare", "r2_bucket"),
            Kind::Kv => ("cloudflare", "kv_namespace"),
            Kind::D1 => ("cloudflare", "d1_database"),
            Kind::Queue => ("cloudflare", "queue"),
            Kind::Pages { .. } => ("cloudflare", "pages_project"),
            Kind::FlyApp { .. } => ("fly", "app"),
        }
    }

    pub fn item(&self, action: Action, reason: impl Into<String>) -> Item {
        let (area, kind) = self.item_kind();
        Item {
            area: area.into(),
            kind: kind.into(),
            key: self.name.clone(),
            action,
            reason: reason.into(),
            source: FILE.into(),
            verify: None,
        }
    }

    /// The name of the API token behind the bucket's access key.
    pub fn token_name(&self) -> String {
        format!("hoist:sync:{}:r2:{}", self.account, self.name)
    }

    pub fn token_item(&self, action: Action, reason: impl Into<String>) -> Item {
        Item {
            kind: "r2_token".into(),
            key: self.token_name(),
            ..self.item(action, reason)
        }
    }

    fn base(&self, rest: &str) -> String {
        format!("/accounts/{}/{rest}", seg(&self.account))
    }
}

/// What `http` says about `r`; GET only. `values` is `None` when hoist must not read any.
pub fn read(http: &Http, r: &Resource, values: Option<&Values>) -> Vec<Item> {
    match look(http, r, values) {
        Ok(items) => items,
        Err(e) => vec![r.item(Action::Unknown, format!("cannot be read: {e}"))],
    }
}

fn look(http: &Http, r: &Resource, values: Option<&Values>) -> Result<Vec<Item>, HttpError> {
    let missing = || r.item(Action::Create, "missing; hoist creates it");
    // The entry of a list with this name, and its id for wrangler's config.
    let in_list = |path: &str, name: &str, id: &str| -> Result<Vec<Item>, HttpError> {
        let list = match http.get_all(&r.base(path), None)? {
            Fetched::Ok(Value::Array(list)) => list,
            Fetched::Ok(_) => return Ok(vec![r.item(Action::Unknown, "unexpected answer")]),
            Fetched::NotFound => return Ok(vec![r.item(Action::Unknown, "no such account (404)")]),
            Fetched::Forbidden(why) => return Ok(vec![r.item(Action::Unknown, why)]),
        };
        let found = list.iter().find(|v| v[name] == r.name.as_str());
        Ok(vec![match found {
            None => missing(),
            Some(v) => match v[id].as_str() {
                Some(id) => r.item(Action::Ok, format!("exists; id {id}")),
                None => r.item(Action::Ok, "exists"),
            },
        }])
    };
    match &r.kind {
        Kind::Kv => in_list("storage/kv/namespaces", "title", "id"),
        Kind::D1 => in_list(
            &format!("d1/database?name={}", seg(&r.name)),
            "name",
            "uuid",
        ),
        Kind::Queue => in_list("queues", "queue_name", "queue_id"),
        Kind::Pages { branch } => {
            let path = r.base(&format!("pages/projects/{}", seg(&r.name)));
            Ok(vec![match http.get_json(&path)? {
                Fetched::NotFound => missing(),
                Fetched::Forbidden(why) => r.item(Action::Unknown, why),
                Fetched::Ok(v) => match (branch, v["result"]["production_branch"].as_str()) {
                    (_, None) => r.item(Action::Unknown, "unexpected answer"),
                    (Some(want), Some(live)) if want != live => r.item(
                        Action::Update,
                        format!("production branch: live `{live}`, want `{want}`"),
                    ),
                    _ => r.item(Action::Ok, "exists"),
                },
            }])
        }
        Kind::FlyApp { org } => Ok(vec![
            match http.get_json(&format!("/apps/{}", seg(&r.name)))? {
                Fetched::NotFound => missing(),
                Fetched::Forbidden(why) => r.item(Action::Unknown, why),
                Fetched::Ok(v) => match v["organization"]["slug"].as_str() {
                    Some(live) if live != org => r.item(
                        Action::Unknown,
                        format!(
                            "it is in the Fly organization `{live}`, not `{org}`; correct `org`"
                        ),
                    ),
                    _ => r.item(Action::Ok, "exists"),
                },
            },
        ]),
        Kind::R2 {
            settings,
            credentials,
        } => {
            let live = r2::read(http, &r.account, settings)?;
            let mut items = Vec::new();
            r2::diff_bucket(settings, &live, &mut |kind, _, action, reason| {
                items.push(Item {
                    kind: kind.into(),
                    ..r.item(action, reason)
                });
            });
            if let Some(c) = credentials {
                items.push(token(http, r, c, values)?);
            }
            Ok(items)
        }
    }
}

/// The bucket's access key: the token by its name, its values by their keys in the store.
fn token(
    http: &Http,
    r: &Resource,
    c: &Credentials,
    values: Option<&Values>,
) -> Result<Item, HttpError> {
    let name = r.token_name();
    let live = match http.get_all("/user/tokens", None)? {
        Fetched::Ok(Value::Array(list)) => list.iter().any(|t| t["name"] == name.as_str()),
        Fetched::Forbidden(why) => return Ok(r.token_item(Action::Unknown, why)),
        _ => return Ok(r.token_item(Action::Unknown, "cannot list the API tokens")),
    };
    let Some(values) = values else {
        return Ok(match live {
            true => r.token_item(
                Action::Unknown,
                "present; the store is not read in an agent session",
            ),
            false => r.token_item(Action::Create, "missing; hoist makes an access key"),
        });
    };
    let [.., id, secret] = c.keys();
    let has = |k: &str| values.contains_key(&(c.store.clone(), k.to_string()));
    let store = &c.store;
    Ok(match (has(&id), has(&secret), live) {
        (true, true, _) => r.token_item(Action::Ok, format!("in store `{store}`")),
        (false, false, false) => r.token_item(
            Action::Create,
            format!(
                "missing; hoist makes an access key for this bucket only and keeps it in store \
                 `{store}`"
            ),
        ),
        (false, false, true) => r.token_item(
            Action::Drift,
            format!(
                "the token exists, but store `{store}` has no `{id}`, and Cloudflare shows a key \
                 only once. Put it there, or delete the token `{name}` \
                 (https://dash.cloudflare.com/profile/api-tokens) to get a new one"
            ),
        ),
        _ => r.token_item(
            Action::Drift,
            format!(
                "store `{store}` has only one of `{id}` and `{secret}`; add the other, or remove \
                 it to get a new pair"
            ),
        ),
    })
}

fn todo(items: &[Item], kind: &str) -> bool {
    items
        .iter()
        .any(|i| i.kind == kind && matches!(i.action, Action::Create | Action::Update))
}

impl Made<'_> {
    pub fn mints(&self) -> bool {
        todo(&self.items, "r2_token")
    }

    /// Create or correct the resource (not its access key). `Err`: the item that failed; what
    /// comes after it is not tried.
    pub fn make(&self) -> Result<(), Box<Item>> {
        let r = self.resource;
        let Some(http) = &self.http else {
            return Ok(());
        };
        let failed = |item: Item, why: String| {
            Box::new(Item {
                action: Action::Drift,
                reason: format!("failed: {why}"),
                ..item
            })
        };
        let (_, kind) = r.item_kind();
        let main = self.items.iter().find(|i| i.kind == kind);
        let post = |path: String, body: Value| {
            http.send_json(Method::Post, &path, Some(&body)).map(|_| ())
        };
        let done = match (main.map(|i| i.action), &r.kind) {
            (Some(Action::Create), Kind::R2 { .. }) => {
                r2::create_bucket(http, &r.account, &r.name, r.location.as_deref())
            }
            (Some(Action::Create), Kind::Kv) => {
                post(r.base("storage/kv/namespaces"), json!({ "title": r.name }))
            }
            (Some(Action::Create), Kind::D1) => {
                let mut body = json!({ "name": r.name });
                if let Some(l) = &r.location {
                    body["primary_location_hint"] = json!(l);
                }
                post(r.base("d1/database"), body)
            }
            (Some(Action::Create), Kind::Queue) => {
                post(r.base("queues"), json!({ "queue_name": r.name }))
            }
            (Some(Action::Create), Kind::Pages { branch }) => {
                let branch = branch.as_deref().unwrap_or("main");
                let body = json!({ "name": r.name, "production_branch": branch });
                post(r.base("pages/projects"), body)
            }
            (Some(Action::Update), Kind::Pages { branch }) => http
                .send_json(
                    Method::Patch,
                    &r.base(&format!("pages/projects/{}", seg(&r.name))),
                    Some(&json!({ "production_branch": branch })),
                )
                .map(|_| ()),
            (Some(Action::Create), Kind::FlyApp { org }) => post(
                "/apps".into(),
                json!({ "app_name": r.name, "org_slug": org }),
            ),
            _ => Ok(()),
        };
        done.map_err(|e| failed(r.item(Action::Drift, ""), e.to_string()))?;
        let Kind::R2 { settings, .. } = &r.kind else {
            return Ok(());
        };
        let rule =
            |kind: &str, write: &dyn Fn() -> Result<(), HoistError>| -> Result<(), Box<Item>> {
                if !todo(&self.items, kind) {
                    return Ok(());
                }
                write().map_err(|e| {
                    let item = Item {
                        kind: kind.into(),
                        ..r.item(Action::Drift, "")
                    };
                    failed(item, e.to_string())
                })
            };
        if let Some(cors) = &settings.cors {
            rule("r2_cors", &|| {
                r2::write_cors(http, &r.account, &r.name, &cors.rule())
            })?;
        }
        rule("r2_lifecycle", &|| {
            r2::write_lifecycle(http, &r.account, &r.name, &settings.rule())
        })
    }

    /// Make the bucket's access key and hand it to `keep`, which stores the pairs in order. A key
    /// that could not be kept is revoked.
    pub fn mint(
        &self,
        groups: &[String],
        keep: impl FnOnce(&str, &[(String, Secret)]) -> Result<(), HoistError>,
    ) -> Result<(), Box<Item>> {
        let r = self.resource;
        let (Some(http), Some(c)) = (&self.http, r.credentials()) else {
            return Ok(());
        };
        let failed = |why: String| Box::new(r.token_item(Action::Drift, format!("failed: {why}")));
        let name = r.token_name();
        let (id, value) = r2::mint_token(http, &r.account, &name, &r.name, groups)
            .map_err(|e| failed(e.to_string()))?;
        let mut made = r2::credentials(&r.account, &r.name, &id, &value);
        drop(value);
        // Some tools take the account instead of the endpoint.
        made.push(("R2_ACCOUNT_ID", Secret::from(r.account.as_str())));
        let pairs: Vec<(String, Secret)> = c
            .keys()
            .into_iter()
            .filter_map(|key| {
                let suffix = key.strip_prefix(&format!("{}_", c.prefix))?;
                let i = made.iter().position(|(k, _)| k[3..] == *suffix)?;
                Some((key, made.swap_remove(i).1))
            })
            .collect();
        keep(&c.store, &pairs).map_err(|e| {
            let token = match revoke_token(http, &id) {
                Ok(()) => "the new token was revoked".to_string(),
                Err(_) => format!(
                    "revoke the new token `{name}` yourself \
                     (https://dash.cloudflare.com/profile/api-tokens)"
                ),
            };
            failed(format!(
                "{e}; {token}. Check that store `{}` has no half of the new `{}_…` pair",
                c.store, c.prefix
            ))
        })
    }
}

pub fn client(r: &Resource, verbose: bool) -> Result<Http, HoistError> {
    remote::service_client(r.service(), verbose)
}

/// How a secret that no store has yet is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    Hex,
    Base64,
    Base64url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generate {
    pub format: Format,
    pub bytes: u16,
}

impl Generate {
    pub fn describe(self) -> String {
        let format = match self.format {
            Format::Hex => "hex",
            Format::Base64 => "base64",
            Format::Base64url => "base64url",
        };
        format!("{} random bytes as {format}", self.bytes)
    }

    /// A new value from the system's random source.
    pub fn value(self) -> Result<Secret, HoistError> {
        use base64::Engine;
        use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
        use ring::rand::{SecureRandom, SystemRandom};
        let mut raw = zeroize::Zeroizing::new(vec![0u8; usize::from(self.bytes)]);
        SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| HoistError::Io("the system gives no randomness".into()))?;
        Ok(Secret::from(match self.format {
            Format::Hex => raw
                .iter()
                .fold(String::with_capacity(raw.len() * 2), |mut s, b| {
                    s.push(char::from(b"0123456789abcdef"[usize::from(b >> 4)]));
                    s.push(char::from(b"0123456789abcdef"[usize::from(b & 15)]));
                    s
                }),
            Format::Base64 => STANDARD.encode(raw.as_slice()),
            Format::Base64url => URL_SAFE_NO_PAD.encode(raw.as_slice()),
        }))
    }
}

/// The item of a secret hoist generates.
pub fn new_secret(s: &SecretRef, g: Generate, action: Action, why: Option<String>) -> Item {
    Item {
        area: "sync".into(),
        kind: "new-secret".into(),
        key: format!("{}/{}", s.store, s.key),
        action,
        reason: why.unwrap_or_else(|| {
            format!(
                "{}, generated and kept in store `{}`",
                g.describe(),
                s.store
            )
        }),
        source: FILE.into(),
        verify: None,
    }
}

/// A bucket with no rules of hoist's.
pub fn plain_bucket(name: &str) -> DesiredR2 {
    DesiredR2 {
        bucket: name.to_string(),
        retention_days: None,
        prefix: String::new(),
        cors: None,
    }
}
