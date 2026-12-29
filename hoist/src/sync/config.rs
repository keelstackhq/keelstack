//! `sync.toml` (spec §19.2): the stores secrets come from and the targets they go to. Names only,
//! never a value; unknown keys are an error.

use super::infra::{Credentials, Format, Generate, Kind as Infra, Resource, plain_bucket};
use crate::error::HoistError;
use crate::r2::R2Cfg;
use crate::secrets::manifest::REPO;
use crate::secrets::{config_err, toml_err};
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

pub const FILE: &str = "sync.toml";
/// `[cloudflare]` of every project, in the folder that holds them (spec §19.11).
pub const CLOUDFLARE: &str = "cloudflare.toml";

/// `[cloudflare]`: the account, and what hoist may do there with the owner's sign-in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Access {
    pub account: Option<String>,
    /// Cloudflare's own names, as `cf user tokens permission-groups list` shows them.
    pub permissions: Vec<String>,
}

impl Access {
    pub fn parse(text: &str, file: &str) -> Result<Access, HoistError> {
        let access: Access = toml::from_str(text).map_err(|e| toml_err(file, text, e))?;
        access.check().map_err(|m| config_err(file, None, m))?;
        Ok(access)
    }

    fn check(&self) -> Result<(), String> {
        if self.account.as_ref().is_some_and(|a| !PLACE.is_match(a)) {
            return Err("the Cloudflare `account` is not an account id".into());
        }
        // Not quoted: it could be a token in the wrong place.
        match self.permissions.iter().all(|p| PERMISSION.is_match(p)) {
            true => Ok(()),
            false => Err(
                "Cloudflare `permissions` holds something that is no permission name; `cf user \
                 tokens permission-groups list` shows them"
                    .into(),
            ),
        }
    }

    /// What this one leaves out comes from `other`.
    fn or(self, other: &Access) -> Access {
        Access {
            account: self.account.or_else(|| other.account.clone()),
            permissions: match self.permissions.is_empty() {
                true => other.permissions.clone(),
                false => self.permissions,
            },
        }
    }
}

/// A secret name every provider takes (GitHub's own rule is narrower, see [`github_name`]).
static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,254}$").expect("valid"));
/// A key in a store. It never starts with `-`, so a command cannot read it as a flag.
static KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_./:@-]{0,254}$").expect("valid"));
/// A Worker or Pages project name, a GitHub environment, a Cloudflare account id.
static PLACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$").expect("valid"));

/// The name of a Cloudflare permission: words, the last one says what it allows.
static PERMISSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Z][A-Za-z0-9.:,&/()'-]{0,40}( [A-Za-z0-9.:,&/()'-]{1,40}){1,9}$")
        .expect("valid")
});

/// The tool in `managed_by`: printed, and never run.
static MANAGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9 ._/:@-]{0,79}$").expect("valid"));

/// Where values are read from: `[stores.<name>]`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Store {
    /// A file of the `ee` env picker: `~/.config/envvars/<file>`, in shell syntax.
    Ee { file: String },
    /// A `.env` file, relative to sync.toml or `~/...`; git must ignore it.
    Dotenv { file: String },
    /// hoist's own environment.
    Env {},
    /// A sops file, relative to sync.toml or `~/...`, decrypted with your own key.
    Sops { file: String },
    /// Any tool that prints one value; `{key}` in an argument is replaced by the key. `write`
    /// stores a new value, which it reads from stdin.
    Command {
        command: Vec<String>,
        write: Option<Vec<String>>,
    },
}

impl Store {
    /// Whether hoist can put a new value into it.
    pub fn takes_values(&self) -> Result<(), &'static str> {
        match self {
            Store::Env {} => Err("an `env` store cannot keep a new value; use another store"),
            Store::Command { write: None, .. } => {
                Err("a `command` store needs `write = [...]` to keep a new value")
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Github,
    CloudflareWorker,
    CloudflarePages,
    Fly,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Github => "github",
            Kind::CloudflareWorker => "cloudflare-worker",
            Kind::CloudflarePages => "cloudflare-pages",
            Kind::Fly => "fly",
        }
    }
}

/// What the owner says about the project; only `hoist sync overview` uses it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Active,
    Paused,
    /// Nothing of it should be left at a provider.
    Retired,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Paused => "paused",
            Status::Retired => "retired",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    version: u32,
    /// The project's `owner/name`: every `github` target that names no `repo`.
    repo: Option<String>,
    #[serde(default)]
    status: Status,
    /// The store of every secret that names none.
    store: Option<String>,
    #[serde(default)]
    cloudflare: Access,
    #[serde(default)]
    stores: BTreeMap<String, Store>,
    #[serde(default)]
    resource: Vec<RawResource>,
    #[serde(default)]
    target: Vec<RawTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ResourceKind {
    CloudflareR2,
    CloudflareKv,
    CloudflareD1,
    CloudflareQueue,
    CloudflarePagesProject,
    FlyApp,
    /// Everything a wrangler config names.
    Wrangler,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawResource {
    #[serde(rename = "type")]
    kind: ResourceKind,
    name: Option<String>,
    account: Option<String>,
    location: Option<String>,
    credentials: Option<String>,
    store: Option<String>,
    retention_days: Option<i64>,
    prefix: Option<String>,
    cors_origins: Option<Vec<String>>,
    cors_methods: Option<Vec<String>>,
    cors_headers: Option<Vec<String>>,
    cors_max_age: Option<i64>,
    branch: Option<String>,
    org: Option<String>,
    file: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTarget {
    #[serde(rename = "type")]
    kind: Kind,
    repo: Option<String>,
    environment: Option<String>,
    allow_unknown_plan: Option<bool>,
    worker: Option<String>,
    project: Option<String>,
    account: Option<String>,
    app: Option<String>,
    deploy: Option<bool>,
    store: Option<String>,
    secrets: Vec<RawSecret>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawSecret {
    Name(String),
    Mapped(Mapped),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapped {
    name: String,
    key: Option<String>,
    store: Option<String>,
    generate: Option<Format>,
    bytes: Option<u16>,
    #[serde(default)]
    optional: bool,
    managed_by: Option<String>,
}

/// One secret of a target: its name there, and the store and key its value comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    pub name: String,
    pub key: String,
    pub store: String,
    /// Made by hoist when the store has none.
    pub generate: Option<Generate>,
    /// Works without it: a missing value is no problem.
    pub optional: bool,
}

/// A secret that another tool writes: hoist sync only looks whether it is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Managed {
    pub name: String,
    /// The tool, as the owner wrote it, e.g. `hoist apply`.
    pub by: String,
}

/// The place a target's secrets live in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Repository secrets, or those of one environment.
    Github {
        owner: String,
        name: String,
        environment: Option<String>,
        /// The owner's GitHub plan cannot be read, and you checked it is not Free (D-032).
        allow_unknown_plan: bool,
    },
    Worker {
        account: String,
        name: String,
    },
    /// `environment` is `production` or `preview`.
    Pages {
        account: String,
        project: String,
        environment: String,
    },
    /// `deploy = false` only stores the values; the app's next deploy takes them.
    Fly {
        app: String,
        deploy: bool,
    },
}

impl Place {
    fn kind(&self) -> Kind {
        match self {
            Place::Github { .. } => Kind::Github,
            Place::Worker { .. } => Kind::CloudflareWorker,
            Place::Pages { .. } => Kind::CloudflarePages,
            Place::Fly { .. } => Kind::Fly,
        }
    }

    /// The provider's name for it, e.g. `acme/app:prod` (a report key).
    pub fn label(&self) -> String {
        match self {
            Place::Github {
                owner,
                name,
                environment,
                ..
            } => match environment {
                Some(e) => format!("{owner}/{name}:{e}"),
                None => format!("{owner}/{name}"),
            },
            Place::Worker { name, .. } => name.clone(),
            Place::Pages {
                project,
                environment,
                ..
            } => format!("{project}:{environment}"),
            Place::Fly { app, .. } => app.clone(),
        }
    }

    /// The id `--target` takes, e.g. `github/acme/app:prod`.
    pub fn id(&self) -> String {
        format!("{}/{}", self.kind().as_str(), self.label())
    }

    /// The id in the state file: with the Cloudflare account, as names repeat across accounts.
    pub fn state_key(&self) -> String {
        match self {
            Place::Worker { account, .. } | Place::Pages { account, .. } => {
                format!("{}@{account}", self.id())
            }
            // GitHub's names ignore case.
            Place::Github { .. } => self.id().to_lowercase(),
            Place::Fly { .. } => self.id(),
        }
    }

    /// Whether `--target <want>` picks it: its id, or its type alone (`cloudflare` for both).
    pub fn picked_by(&self, want: &str) -> bool {
        let kind = self.kind().as_str();
        want == self.id()
            || want == kind
            || (want == "cloudflare" && kind.starts_with("cloudflare-"))
    }

    /// The report area and item kind.
    pub fn item_kind(&self) -> (&'static str, &'static str) {
        match self {
            Place::Github {
                environment: None, ..
            } => ("github", "secret"),
            Place::Github { .. } => ("github", "environment-secret"),
            Place::Worker { .. } => ("cloudflare", "worker-secret"),
            Place::Pages { .. } => ("cloudflare", "pages-secret"),
            Place::Fly { .. } => ("fly", "secret"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub place: Place,
    pub secrets: Vec<SecretRef>,
    pub managed: Vec<Managed>,
}

impl Target {
    /// Whether sync.toml lists the secret here, whoever writes it.
    pub fn lists(&self, name: &str) -> bool {
        self.secrets.iter().any(|s| s.name == name) || self.managed.iter().any(|m| m.name == name)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncFile {
    /// The project's repo, when the file names it.
    pub repo: Option<(String, String)>,
    pub status: Status,
    /// `[cloudflare]`, completed with what all projects share.
    pub cloudflare: Access,
    /// The store of every secret that names none.
    pub store: Option<String>,
    pub stores: BTreeMap<String, Store>,
    pub resources: Vec<Resource>,
    pub targets: Vec<Target>,
}

/// `owner/name` as its two parts.
pub fn owner_name(repo: &str) -> Option<(String, String)> {
    let (owner, name) = repo.split_once('/').filter(|_| REPO.is_match(repo))?;
    Some((owner.into(), name.into()))
}

/// What a target that leaves out `repo` or `account` gets. A closure runs only when needed.
pub struct Defaults<'a> {
    /// The repo when the file has no `repo` of its own: `owner/name` behind `origin`.
    pub repo: &'a dyn Fn() -> Result<(String, String), HoistError>,
    /// `CLOUDFLARE_ACCOUNT_ID`.
    pub account: Option<String>,
    /// What all projects share.
    pub cloudflare: Access,
    /// The JSON of a wrangler config, by its path relative to sync.toml.
    pub wrangler: &'a dyn Fn(&str) -> Result<serde_json::Value, HoistError>,
}

/// GitHub's rule for an Actions secret name.
fn github_name(name: &str) -> Result<(), &'static str> {
    if name
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("GITHUB_"))
    {
        return Err("GitHub rejects names starting with `GITHUB_`");
    }
    match name.chars().any(|c| c.is_ascii_lowercase()) {
        true => Err("GitHub stores names in upper case; write it that way"),
        false => Ok(()),
    }
}

/// How the credentials of common providers start: a value pasted where a name belongs. Such a text
/// may be a valid name, and names are printed.
static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(gh[pousr]_|github_pat_|glpat-|sk-|sk_live_|sk_test_|rk_live_|rk_test_|whsec_|xox[a-z]-|npm_[a-z0-9]{30}|(AKIA|ASIA)[A-Z0-9]{16}$|AIza[a-z0-9_-]{30}|fo1_|fm[12][a-z]?_|eyJ[a-z0-9_-]{10}|age-secret-key-)",
    )
    .expect("valid")
});

impl SyncFile {
    pub fn parse(text: &str, file: &str, defaults: &Defaults) -> Result<SyncFile, HoistError> {
        let raw: RawFile = toml::from_str(text).map_err(|e| toml_err(file, text, e))?;
        let bad = |m: String| config_err(file, None, m);
        if raw.version != 1 {
            return Err(bad(format!(
                "version {} is not supported; use `version = 1`",
                raw.version
            )));
        }
        let repo = match &raw.repo {
            None => None,
            Some(r) => Some(owner_name(r).ok_or_else(|| bad("`repo` is not owner/name".into()))?),
        };
        raw.cloudflare
            .check()
            .map_err(|m| bad(format!("[cloudflare]: {m}")))?;
        let cloudflare = raw.cloudflare.clone().or(&defaults.cloudflare);
        let defaults = &Defaults {
            repo: &|| repo.clone().map_or_else(defaults.repo, Ok),
            account: cloudflare.account.clone().or(defaults.account.clone()),
            cloudflare: Access::default(),
            wrangler: defaults.wrangler,
        };
        for (name, store) in &raw.stores {
            check_store(store).map_err(|m| bad(format!("[stores.{name}]: {m}")))?;
        }
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        for (i, t) in raw.target.iter().enumerate() {
            let at = format!("[[target]] {} ({})", i + 1, t.kind.as_str());
            let bad = |m: String| bad(format!("{at}: {m}"));
            let place = place(t, defaults).map_err(|e| match e {
                PlaceError::Bad(m) => bad(m),
                PlaceError::Other(e) => e,
            })?;
            if !seen.insert(place.state_key()) {
                return Err(bad(format!(
                    "{} is declared twice; put its secrets in one [[target]]",
                    place.id()
                )));
            }
            let default = t.store.as_ref().or(raw.store.as_ref());
            let (secrets, managed) = secrets(t, default, &raw.stores).map_err(bad)?;
            targets.push(Target {
                place,
                secrets,
                managed,
            });
        }
        same_generate(&targets).map_err(bad)?;
        let resources = resources(&raw, file, defaults)?;
        if targets.is_empty() && raw.resource.is_empty() && repo.is_none() {
            return Err(bad(
                "no [[target]] and no [[resource]]; see hoist/examples/sync.toml for one of each \
                 type"
                    .into(),
            ));
        }
        Ok(SyncFile {
            repo,
            status: raw.status,
            cloudflare,
            store: raw.store,
            stores: raw.stores,
            resources,
            targets,
        })
    }
}

fn check_store(store: &Store) -> Result<(), String> {
    match store {
        Store::Ee { file } => {
            let plain = !file.is_empty()
                && !file.contains(['/', '\\'])
                && !file.chars().any(char::is_control)
                && ![".", "..", ".ee_history", ".ee_counts"].contains(&file.as_str());
            match plain {
                true => Ok(()),
                false => Err("`file` must be the name `ee` lists, not a path".into()),
            }
        }
        Store::Dotenv { file } | Store::Sops { file } => match file.is_empty() {
            true => Err("`file` is empty".into()),
            false => Ok(()),
        },
        Store::Env {} => Ok(()),
        Store::Command { command, write } => {
            if let Some(w) = write
                && (w
                    .first()
                    .is_none_or(|p| p.is_empty() || p.contains("{key}"))
                    || !w.iter().any(|a| a.contains("{key}")))
            {
                return Err(
                    "`write` needs a program and `{key}` in an argument after it; it reads the \
                     value from stdin"
                        .into(),
                );
            }
            if command.first().is_none_or(|p| p.is_empty()) {
                return Err("`command` needs a program".into());
            }
            if command[0].contains("{key}") || !command.iter().any(|a| a.contains("{key}")) {
                return Err("`command` needs `{key}` in an argument after the program".into());
            }
            Ok(())
        }
    }
}

enum PlaceError {
    Bad(String),
    Other(HoistError),
}

fn place(t: &RawTarget, defaults: &Defaults) -> Result<Place, PlaceError> {
    let bad = |m: String| Err(PlaceError::Bad(m));
    let given = [
        ("repo", t.repo.is_some()),
        ("environment", t.environment.is_some()),
        ("allow_unknown_plan", t.allow_unknown_plan.is_some()),
        ("worker", t.worker.is_some()),
        ("project", t.project.is_some()),
        ("account", t.account.is_some()),
        ("app", t.app.is_some()),
        ("deploy", t.deploy.is_some()),
    ];
    let takes: &[&str] = match t.kind {
        Kind::Github => &["repo", "environment", "allow_unknown_plan"],
        Kind::CloudflareWorker => &["worker", "account"],
        Kind::CloudflarePages => &["project", "environment", "account"],
        Kind::Fly => &["app", "deploy"],
    };
    if let Some((k, _)) = given.iter().find(|(k, set)| *set && !takes.contains(k)) {
        return bad(format!(
            "`{k}` does not belong here; this type takes {}",
            takes.join(", ")
        ));
    }
    let named = |key: &str, v: &Option<String>| match v {
        Some(v) if PLACE.is_match(v) => Ok(v.clone()),
        Some(_) => Err(PlaceError::Bad(format!(
            "`{key}` may hold only letters, digits, `.`, `_` and `-`"
        ))),
        None => Err(PlaceError::Bad(format!("`{key}` is missing"))),
    };
    let account = || match (&t.account, &defaults.account) {
        (None, None) => Err(PlaceError::Bad(
            "no Cloudflare account id: add `account` here or under `[cloudflare]`, or set \
             CLOUDFLARE_ACCOUNT_ID"
                .into(),
        )),
        (None, env) => named("CLOUDFLARE_ACCOUNT_ID", env),
        (own, _) => named("account", own),
    };
    Ok(match t.kind {
        Kind::Github => {
            let (owner, name) = match &t.repo {
                Some(r) => match owner_name(r) {
                    Some(repo) => repo,
                    None => return bad("`repo` is not owner/name".into()),
                },
                None => (defaults.repo)().map_err(PlaceError::Other)?,
            };
            Place::Github {
                owner,
                name,
                environment: match &t.environment {
                    None => None,
                    e => Some(named("environment", e)?),
                },
                allow_unknown_plan: t.allow_unknown_plan.unwrap_or(false),
            }
        }
        Kind::CloudflareWorker => Place::Worker {
            name: named("worker", &t.worker)?,
            account: account()?,
        },
        Kind::CloudflarePages => Place::Pages {
            project: named("project", &t.project)?,
            environment: match t.environment.as_deref() {
                None => "production".into(),
                Some(e @ ("production" | "preview")) => e.into(),
                Some(_) => return bad("`environment` is `production` or `preview`".into()),
            },
            account: account()?,
        },
        Kind::Fly => Place::Fly {
            app: match &t.app {
                Some(a) if crate::fly::valid_app(a) => a.clone(),
                Some(_) => return bad("`app` is not a Fly app name".into()),
                None => return bad("`app` is missing".into()),
            },
            deploy: t.deploy.unwrap_or(true),
        },
    })
}

fn secrets(
    t: &RawTarget,
    default: Option<&String>,
    stores: &BTreeMap<String, Store>,
) -> Result<(Vec<SecretRef>, Vec<Managed>), String> {
    let mut out: Vec<SecretRef> = Vec::new();
    let mut managed: Vec<Managed> = Vec::new();
    for (i, s) in t.secrets.iter().enumerate() {
        // By position until the text is known to be a name: a pasted value is never echoed.
        let nth = i + 1;
        let (name, key, store) = match s {
            RawSecret::Name(n) => (n, n, None),
            RawSecret::Mapped(m) => (&m.name, m.key.as_ref().unwrap_or(&m.name), m.store.as_ref()),
        };
        let generate = match s {
            RawSecret::Name(_) => None,
            RawSecret::Mapped(m) => match (m.generate, m.bytes.unwrap_or(32)) {
                (None, _) if m.bytes.is_some() => {
                    return Err(format!("secret {nth}: `bytes` needs `generate`"));
                }
                (None, _) => None,
                (Some(format), bytes @ 16..=512) => Some(Generate { format, bytes }),
                (Some(_), _) => return Err(format!("secret {nth}: `bytes` is 16 to 512")),
            },
        };
        if !NAME.is_match(name) {
            return Err(format!(
                "secret {nth}: the name must match [A-Za-z_][A-Za-z0-9_]* (names only, never \
                 NAME=value)"
            ));
        }
        if CREDENTIAL.is_match(name) || CREDENTIAL.is_match(key) {
            return Err(format!(
                "secret {nth} looks like a credential, not like a name. sync.toml holds names \
                 only; if it is a real value, replace it at its provider"
            ));
        }
        if t.kind == Kind::Github {
            github_name(name).map_err(|why| format!("secret {nth}: {why}"))?;
        }
        if !KEY.is_match(key) {
            return Err(format!(
                "secret {nth}: `key` may hold only letters, digits and `_./:@-`"
            ));
        }
        if out.iter().any(|s| &s.name == name) || managed.iter().any(|m| &m.name == name) {
            return Err(format!("secret `{name}` is listed twice"));
        }
        let mut optional = false;
        if let RawSecret::Mapped(m) = s {
            if let Some(by) = &m.managed_by {
                if m.key.is_some() || m.store.is_some() || generate.is_some() || m.optional {
                    return Err(format!(
                        "secret `{name}`: with `managed_by` hoist sync never writes it, so it \
                         takes no `key`, `store`, `generate`, `bytes` or `optional`"
                    ));
                }
                if !MANAGER.is_match(by) || CREDENTIAL.is_match(by) {
                    return Err(format!(
                        "secret `{name}`: `managed_by` is the tool that writes it, such as \
                         \"hoist apply\": letters, digits, spaces and `._/:@-`, up to 80"
                    ));
                }
                managed.push(Managed {
                    name: name.clone(),
                    by: by.clone(),
                });
                continue;
            }
            if m.optional && generate.is_some() {
                return Err(format!(
                    "secret `{name}`: hoist makes a `generate` value itself, so it is never \
                     missing; remove `optional`"
                ));
            }
            optional = m.optional;
        }
        let Some(store) = store.or(default) else {
            return Err(format!(
                "secret `{name}` has no store: add `store = \"...\"` at the top of the file, to \
                 the target or to the secret"
            ));
        };
        let Some(cfg) = stores.get(store) else {
            return Err(format!(
                "secret `{name}`: its `store` is not declared; declared: {}",
                stores.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        };
        // hoist's own credentials are never values to push from its environment (spec §8, R21).
        if matches!(cfg, Store::Env {}) && super::OWN_CREDENTIALS.contains(&key.as_str()) {
            return Err(format!(
                "secret `{name}`: {key} in the environment is hoist's own credential, not a \
                 value to sync; keep it in another store or give it another key"
            ));
        }
        if generate.is_some() {
            cfg.takes_values()
                .map_err(|why| format!("secret `{name}`: `generate`: {why}"))?;
            new_key(cfg, key).map_err(|why| format!("secret `{name}`: {why}"))?;
        }
        out.push(SecretRef {
            name: name.clone(),
            key: key.clone(),
            store: store.clone(),
            generate,
            optional,
        });
    }
    Ok((out, managed))
}

/// An env file holds only variable names.
pub fn new_key(store: &Store, key: &str) -> Result<(), &'static str> {
    match store {
        Store::Ee { .. } | Store::Dotenv { .. } if !NAME.is_match(key) => {
            Err("a new value in an env file needs a `key` of letters, digits and `_`")
        }
        _ => Ok(()),
    }
}

/// One store key has one way to be made.
fn same_generate(targets: &[Target]) -> Result<(), String> {
    let mut seen: BTreeMap<(&str, &str), Generate> = BTreeMap::new();
    for s in targets.iter().flat_map(|t| &t.secrets) {
        let Some(g) = s.generate else { continue };
        if *seen.entry((&s.store, &s.key)).or_insert(g) != g {
            return Err(format!(
                "key `{}` of store `{}` has two different `generate`",
                s.key, s.store
            ));
        }
    }
    Ok(())
}

/// The `[[resource]]`s, with what a wrangler config names; a resource of its own wins over that.
fn resources(raw: &RawFile, file: &str, defaults: &Defaults) -> Result<Vec<Resource>, HoistError> {
    let mut out: Vec<Resource> = Vec::new();
    let mut inferred = Vec::new();
    for (i, r) in raw.resource.iter().enumerate() {
        let bad = |m: String| config_err(file, None, format!("[[resource]] {}: {m}", i + 1));
        if r.kind == ResourceKind::Wrangler {
            only(r, &["file", "account"]).map_err(bad)?;
            let path = r.file.as_deref().unwrap_or("wrangler.jsonc");
            let config = (defaults.wrangler)(path)?;
            inferred.extend(from_wrangler(r, path, &config, defaults).map_err(bad)?);
            continue;
        }
        let one = resource(r, raw, file, defaults).map_err(bad)?;
        if out.iter().any(|o| o.unique() == one.unique()) {
            return Err(bad(format!("{} is declared twice", one.id())));
        }
        out.push(one);
    }
    for r in inferred {
        if !out.iter().any(|o| o.unique() == r.unique()) {
            out.push(r);
        }
    }
    let mut keys = HashSet::new();
    for c in out.iter().filter_map(Resource::credentials) {
        if !c.refs().all(|k| keys.insert(k)) {
            return Err(config_err(
                file,
                None,
                format!(
                    "two buckets keep their access key as `{}_…` in store `{}`; give each its own \
                     `credentials`",
                    c.prefix, c.store
                ),
            ));
        }
    }
    Ok(out)
}

/// `Err` names a key that is set and is not one of `takes`.
fn only(r: &RawResource, takes: &[&str]) -> Result<(), String> {
    let given = [
        ("name", r.name.is_some()),
        ("account", r.account.is_some()),
        ("location", r.location.is_some()),
        ("credentials", r.credentials.is_some()),
        ("store", r.store.is_some()),
        ("retention_days", r.retention_days.is_some()),
        ("prefix", r.prefix.is_some()),
        ("cors_origins", r.cors_origins.is_some()),
        ("cors_methods", r.cors_methods.is_some()),
        ("cors_headers", r.cors_headers.is_some()),
        ("cors_max_age", r.cors_max_age.is_some()),
        ("branch", r.branch.is_some()),
        ("org", r.org.is_some()),
        ("file", r.file.is_some()),
    ];
    match given.iter().find(|(k, set)| *set && !takes.contains(k)) {
        Some((k, _)) => Err(format!(
            "`{k}` does not belong here; this type takes {}",
            takes.join(", ")
        )),
        None => Ok(()),
    }
}

fn cloudflare_account(own: Option<&String>, defaults: &Defaults) -> Result<String, String> {
    match own.or(defaults.account.as_ref()) {
        Some(a) if PLACE.is_match(a) => Ok(a.clone()),
        Some(_) => Err("the Cloudflare account id is not valid".into()),
        None => Err(
            "no Cloudflare account id: add `account` here or under `[cloudflare]`, or set \
             CLOUDFLARE_ACCOUNT_ID"
                .into(),
        ),
    }
}

fn resource(
    r: &RawResource,
    raw: &RawFile,
    file: &str,
    defaults: &Defaults,
) -> Result<Resource, String> {
    only(
        r,
        match r.kind {
            ResourceKind::CloudflareR2 => &[
                "name",
                "account",
                "location",
                "credentials",
                "store",
                "retention_days",
                "prefix",
                "cors_origins",
                "cors_methods",
                "cors_headers",
                "cors_max_age",
            ],
            ResourceKind::CloudflareD1 => &["name", "account", "location"],
            ResourceKind::CloudflarePagesProject => &["name", "account", "branch"],
            ResourceKind::FlyApp => &["name", "org"],
            _ => &["name", "account"],
        },
    )?;
    let name = r.name.clone().ok_or("`name` is missing")?;
    if let Some(l) = &r.location
        && !["wnam", "enam", "weur", "eeur", "apac", "oc"].contains(&l.as_str())
    {
        return Err("`location` is one of wnam, enam, weur, eeur, apac, oc".into());
    }
    let slug = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let kind = match r.kind {
        ResourceKind::CloudflareR2 => {
            if !crate::r2::valid_bucket(&name) {
                return Err("an R2 bucket name is 3 to 63 of a-z, 0-9 and `-`".into());
            }
            let cfg = R2Cfg {
                bucket: Some(name.clone()),
                retention_days: r.retention_days,
                prefix: r.prefix.clone(),
                cors_origins: r.cors_origins.clone(),
                cors_methods: r.cors_methods.clone(),
                cors_headers: r.cors_headers.clone(),
                cors_max_age: r.cors_max_age,
            };
            let plain = R2Cfg {
                bucket: Some(name.clone()),
                ..R2Cfg::default()
            };
            let settings = match cfg == plain {
                true => plain_bucket(&name),
                false => crate::r2::desired_from_cfg(file, &Some(cfg))
                    .map_err(|e| match e {
                        HoistError::Config { message, .. } => {
                            message.replace("[cloudflare.r2] ", "")
                        }
                        e => e.to_string(),
                    })?
                    .unwrap_or_else(|| plain_bucket(&name)),
            };
            if r.store.is_some() && r.credentials.is_none() {
                return Err("`store` needs `credentials`".into());
            }
            let credentials = match &r.credentials {
                None => None,
                Some(prefix) => {
                    if !NAME.is_match(prefix) || CREDENTIAL.is_match(prefix) {
                        return Err(
                            "`credentials` is the prefix of the store keys, such as \"R2\" for \
                             R2_ACCESS_KEY_ID"
                                .into(),
                        );
                    }
                    let store = r.store.as_ref().or(raw.store.as_ref());
                    let store = store.ok_or("`credentials` needs a `store`")?;
                    raw.stores
                        .get(store)
                        .ok_or("its `store` is not declared")?
                        .takes_values()?;
                    Some(Credentials {
                        store: store.clone(),
                        prefix: prefix.clone(),
                    })
                }
            };
            Infra::R2 {
                settings: Box::new(settings),
                credentials,
            }
        }
        ResourceKind::CloudflareKv => {
            if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
                return Err("`name` is the title of the namespace, up to 512 characters".into());
            }
            Infra::Kv
        }
        ResourceKind::CloudflareD1 | ResourceKind::CloudflareQueue if !PLACE.is_match(&name) => {
            return Err("`name` may hold only letters, digits, `.`, `_` and `-`".into());
        }
        ResourceKind::CloudflareD1 => Infra::D1,
        ResourceKind::CloudflareQueue => Infra::Queue,
        ResourceKind::CloudflarePagesProject => {
            if !slug(&name) {
                return Err("a Pages project name is lower-case letters, digits and `-`".into());
            }
            Infra::Pages {
                branch: r.branch.clone(),
            }
        }
        ResourceKind::FlyApp => {
            let org = r
                .org
                .clone()
                .ok_or("`org` is missing: the Fly organization slug")?;
            if !slug(&name) || !slug(&org) {
                return Err("`name` and `org` are lower-case letters, digits and `-`".into());
            }
            Infra::FlyApp { org }
        }
        ResourceKind::Wrangler => return Err("not a single resource".into()),
    };
    Ok(Resource {
        account: match r.kind {
            ResourceKind::FlyApp => String::new(),
            _ => cloudflare_account(r.account.as_ref(), defaults)?,
        },
        kind,
        name,
        location: r.location.clone(),
    })
}

/// The buckets, D1 databases and queues a wrangler config binds, in every environment. A KV binding
/// has only an id, so its namespace needs a resource of its own.
fn from_wrangler(
    r: &RawResource,
    path: &str,
    config: &serde_json::Value,
    defaults: &Defaults,
) -> Result<Vec<Resource>, String> {
    let own = config["account_id"].as_str().map(str::to_string);
    let account = cloudflare_account(r.account.as_ref().or(own.as_ref()), defaults)?;
    let mut out: Vec<Resource> = Vec::new();
    let envs = config["env"]
        .as_object()
        .into_iter()
        .flat_map(|e| e.values());
    for scope in std::iter::once(config).chain(envs) {
        for (list, field, kind) in [
            ("/r2_buckets", "bucket_name", ResourceKind::CloudflareR2),
            ("/d1_databases", "database_name", ResourceKind::CloudflareD1),
            ("/queues/producers", "queue", ResourceKind::CloudflareQueue),
            ("/queues/consumers", "queue", ResourceKind::CloudflareQueue),
            (
                "/queues/consumers",
                "dead_letter_queue",
                ResourceKind::CloudflareQueue,
            ),
        ] {
            let bindings = scope.pointer(list).and_then(|v| v.as_array());
            for b in bindings.into_iter().flatten() {
                let Some(name) = b[field].as_str() else {
                    continue;
                };
                if !PLACE.is_match(name) {
                    return Err(format!("{path}: a `{field}` is not a valid name"));
                }
                if b["jurisdiction"].is_string() {
                    eprintln!(
                        "warning: {path}: `{name}` has a jurisdiction; hoist does not manage it"
                    );
                    continue;
                }
                let kind = match kind {
                    ResourceKind::CloudflareR2 => Infra::R2 {
                        settings: Box::new(plain_bucket(name)),
                        credentials: None,
                    },
                    ResourceKind::CloudflareD1 => Infra::D1,
                    _ => Infra::Queue,
                };
                let one = Resource {
                    kind,
                    account: account.clone(),
                    name: name.to_string(),
                    location: None,
                };
                if !out.contains(&one) {
                    out.push(one);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<SyncFile, String> {
        let defaults = Defaults {
            repo: &|| Ok(("acme".into(), "x".into())),
            account: Some("acc".into()),
            cloudflare: Access::default(),
            wrangler: &|_| {
                Ok(serde_json::json!({
                    "r2_buckets": [{"binding": "A", "bucket_name": "uploads"}],
                    "kv_namespaces": [{"binding": "K", "id": "x"}],
                    "d1_databases": [{"binding": "D", "database_name": "app", "database_id": "x"}],
                    "queues": {"producers": [{"queue": "jobs"}], "consumers": [{"queue": "jobs", "dead_letter_queue": "dead"}]},
                    "env": {"dev": {"r2_buckets": [{"bucket_name": "uploads-dev"}, {"bucket_name": "eu", "jurisdiction": "eu"}]}},
                }))
            },
        };
        SyncFile::parse(text, FILE, &defaults).map_err(|e| e.to_string())
    }

    const HEAD: &str = "version = 1\nstore = \"ee\"\n[stores.ee]\ntype = \"ee\"\nfile = \"app\"\n";

    #[test]
    fn every_type_with_its_defaults() {
        let f = parse(&format!(
            "{HEAD}[stores.op]\ntype = \"command\"\ncommand = [\"op\", \"read\", \"{{key}}\"]\n\
             [[target]]\ntype = \"github\"\nsecrets = [\"A\"]\n\
             [[target]]\ntype = \"github\"\nrepo = \"o/r\"\nenvironment = \"prod\"\n\
             secrets = [{{ name = \"B\", key = \"op://v/b\", store = \"op\" }}]\n\
             [[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = []\n\
             [[target]]\ntype = \"cloudflare-pages\"\nproject = \"site\"\nsecrets = []\n\
             [[target]]\ntype = \"fly\"\napp = \"api\"\nsecrets = []\n"
        ))
        .unwrap();
        let ids: Vec<String> = f.targets.iter().map(|t| t.place.id()).collect();
        assert_eq!(
            ids,
            [
                "github/acme/x",
                "github/o/r:prod",
                "cloudflare-worker/api",
                "cloudflare-pages/site:production",
                "fly/api"
            ]
        );
        assert_eq!(f.targets[1].secrets[0].key, "op://v/b");
        assert_eq!(f.targets[1].secrets[0].store, "op");
        assert!(f.targets[2].place.picked_by("cloudflare"));
        assert!(!f.targets[4].place.picked_by("cloudflare"));
    }

    #[test]
    fn mistakes_name_the_fix_and_never_echo_a_value() {
        let target = |body: &str| format!("{HEAD}[[target]]\n{body}");
        for (text, needle) in [
            ("version = 2\n".to_string(), "version = 1"),
            (HEAD.to_string(), "no [[target]] and no [[resource]]"),
            (target("type = \"fly\"\nsecrets = []"), "`app` is missing"),
            (
                target("type = \"fly\"\napp = \"a\"\nworker = \"w\"\nsecrets = []"),
                "`worker` does not belong",
            ),
            (
                target("type = \"github\"\nsecrets = [\"GITHUB_X\"]"),
                "GITHUB_",
            ),
            (
                target(
                    "type = \"github\"\nsecrets = [{ name = \"A\", managed_by = \"ci\", key = \"K\" }]",
                ),
                "takes no `key`",
            ),
            (
                target("type = \"github\"\nsecrets = [{ name = \"A\", managed_by = \"ghp_abc\" }]"),
                "`managed_by` is the tool",
            ),
            (
                target("type = \"github\"\nsecrets = [{ name = \"A\", managed_by = \"a`b\" }]"),
                "`managed_by` is the tool",
            ),
            (
                target(
                    "type = \"github\"\nsecrets = [{ name = \"A\", optional = true, generate = \"hex\" }]",
                ),
                "remove `optional`",
            ),
            (
                target("type = \"github\"\nsecrets = [\"low\"]"),
                "upper case",
            ),
            (
                target("type = \"github\"\nsecrets = [\"A=hunter2\"]"),
                "never NAME=value",
            ),
            (
                target("type = \"github\"\nsecrets = [\"A\", \"A\"]"),
                "twice",
            ),
            (
                target("type = \"github\"\nsecrets = [{ name = \"A\", store = \"no\" }]"),
                "its `store` is not declared",
            ),
            (
                target(
                    "type = \"github\"\nsecrets = []\n[[target]]\ntype = \"github\"\nrepo = \"Acme/X\"\nsecrets = []",
                ),
                "declared twice",
            ),
            (
                target(
                    "type = \"cloudflare-pages\"\nproject = \"p\"\nenvironment = \"x\"\nsecrets = []",
                ),
                "`production` or `preview`",
            ),
            (
                "version = 1\n[stores.e]\ntype = \"ee\"\nfile = \"../x\"\n".to_string(),
                "not a path",
            ),
            (
                "version = 1\n[stores.c]\ntype = \"command\"\ncommand = [\"op\"]\n".to_string(),
                "{key}",
            ),
            (
                format!(
                    "{}[[target]]\ntype = \"fly\"\napp = \"a\"\nsecrets = [\"FLY_API_TOKEN\"]\n",
                    "version = 1\nstore = \"e\"\n[stores.e]\ntype = \"env\"\n"
                ),
                "own credential",
            ),
            (format!("{HEAD}value = \"hunter2\"\n"), "unknown field"),
        ] {
            let err = parse(&text).unwrap_err();
            assert!(err.contains(needle), "{needle}: {err}");
            assert!(!err.contains("hunter2"), "{err}");
        }
    }

    #[test]
    fn a_wrangler_config_names_resources_and_an_own_one_wins() {
        let f = parse(
            "version = 1\n[[resource]]\ntype = \"wrangler\"\n\
             [[resource]]\ntype = \"cloudflare-r2\"\nname = \"uploads\"\nretention_days = 7\n",
        )
        .unwrap();
        let ids: Vec<String> = f.resources.iter().map(Resource::id).collect();
        assert_eq!(
            ids,
            [
                "cloudflare-r2/uploads",
                "cloudflare-d1/app",
                "cloudflare-queue/jobs",
                "cloudflare-queue/dead",
                "cloudflare-r2/uploads-dev"
            ]
        );
        let Infra::R2 { settings, .. } = &f.resources[0].kind else {
            panic!("a bucket")
        };
        assert_eq!(settings.retention_days, Some(7));
    }

    #[test]
    fn mistakes_in_a_resource_or_a_generated_secret_name_the_fix() {
        let res =
            |body: &str| format!("{HEAD}[stores.env]\ntype = \"env\"\n[[resource]]\n{body}\n");
        let gen_ = |body: &str| {
            format!(
                "{HEAD}[stores.env]\ntype = \"env\"\n[[target]]\ntype = \"fly\"\napp = \"a\"\nsecrets = [{body}]\n"
            )
        };
        for (text, needle) in [
            (res("type = \"cloudflare-r2\""), "`name` is missing"),
            (res("type = \"cloudflare-r2\"\nname = \"No\""), "3 to 63"),
            (
                res("type = \"cloudflare-kv\"\nname = \"a\"\nlocation = \"weur\""),
                "`location` does not belong",
            ),
            (
                res("type = \"cloudflare-d1\"\nname = \"a\"\nlocation = \"moon\""),
                "one of wnam",
            ),
            (res("type = \"fly-app\"\nname = \"a\""), "`org` is missing"),
            (
                res("type = \"cloudflare-r2\"\nname = \"abc\"\nretention_days = 0"),
                "out of range",
            ),
            (
                res(
                    "type = \"cloudflare-r2\"\nname = \"abc\"\ncredentials = \"R2\"\nstore = \"env\"",
                ),
                "cannot keep",
            ),
            (
                res(
                    "type = \"cloudflare-kv\"\nname = \"a\"\n[[resource]]\ntype = \"cloudflare-kv\"\nname = \"a\"",
                ),
                "declared twice",
            ),
            (
                res(
                    "type = \"cloudflare-r2\"\nname = \"abc\"\ncredentials = \"R2\"\n[[resource]]\ntype = \"cloudflare-r2\"\nname = \"abd\"\ncredentials = \"R2\"",
                ),
                "its own",
            ),
            (gen_("{ name = \"A\", bytes = 32 }"), "needs `generate`"),
            (
                gen_("{ name = \"A\", generate = \"hex\", bytes = 4 }"),
                "16 to 512",
            ),
            (
                gen_("{ name = \"A\", generate = \"hex\", store = \"env\" }"),
                "cannot keep",
            ),
            (
                gen_("{ name = \"A\", generate = \"hex\", key = \"a/b\" }"),
                "env file",
            ),
            (
                gen_(
                    "{ name = \"A\", generate = \"hex\" }, { name = \"B\", key = \"A\", generate = \"base64\" }",
                ),
                "two different",
            ),
        ] {
            let err = parse(&text).unwrap_err();
            assert!(err.contains(needle), "{needle}: {err}");
        }
    }

    #[test]
    fn a_credential_pasted_as_a_name_or_key_is_refused_and_not_echoed() {
        // Built here, so no scanner takes the source for a leak.
        let pasted = [
            format!("sk-{}", "ant-canary-123456"),
            format!("ghp{}", "_canarycanarycanarycanary"),
            format!("github{}", "_pat_canary"),
            format!("sk_{}", "live_canary"),
            "lower_canary".to_string(),
            "canary/with+more=".to_string(),
        ];
        for p in &pasted {
            let secrets = format!("secrets = [\"A\", \"{p}\"]");
            let err =
                parse(&format!("{HEAD}[[target]]\ntype = \"github\"\n{secrets}")).unwrap_err();
            assert!(err.contains("secret 2"), "{err}");
            assert!(!err.contains("canary"), "{err}");
        }
        for p in &pasted[..4] {
            let secrets = format!("secrets = [{{ name = \"A\", key = \"{p}\" }}, \"{p}\"]");
            let err = parse(&format!(
                "{HEAD}[[target]]\ntype = \"fly\"\napp = \"a\"\n{secrets}"
            ))
            .unwrap_err();
            assert!(err.contains("looks like a credential"), "{err}");
            assert!(!err.contains("canary"), "{err}");
        }
        for name in ["SK_KEY", "NPM_TOKEN", "SKIP", "GHCR_TOKEN"] {
            let text =
                format!("{HEAD}[[target]]\ntype = \"fly\"\napp = \"a\"\nsecrets = [\"{name}\"]");
            assert!(parse(&text).is_ok(), "{name}");
        }
    }
}
