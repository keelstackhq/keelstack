//! `sync.toml` (spec §19.2): the stores secrets come from and the targets they go to. Names only,
//! never a value; unknown keys are an error.

use crate::error::HoistError;
use crate::secrets::manifest::REPO;
use crate::secrets::{config_err, toml_err};
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

pub const FILE: &str = "sync.toml";

/// A secret name every provider takes (GitHub's own rule is narrower, see [`github_name`]).
static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,254}$").expect("valid"));
/// A key in a store. It never starts with `-`, so a command cannot read it as a flag.
static KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_./:@-]{0,254}$").expect("valid"));
/// A Worker or Pages project name, a GitHub environment, a Cloudflare account id.
static PLACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$").expect("valid"));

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
    /// Any tool that prints one value; `{key}` in an argument is replaced by the key.
    Command { command: Vec<String> },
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

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    version: u32,
    /// The store of every secret that names none.
    store: Option<String>,
    #[serde(default)]
    stores: BTreeMap<String, Store>,
    #[serde(default)]
    target: Vec<RawTarget>,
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
}

/// One secret of a target: its name there, and the store and key its value comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    pub name: String,
    pub key: String,
    pub store: String,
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncFile {
    pub stores: BTreeMap<String, Store>,
    pub targets: Vec<Target>,
}

/// What a target that leaves out `repo` or `account` gets. A closure runs only when needed.
pub struct Defaults<'a> {
    /// `owner/name` behind `origin`.
    pub repo: &'a dyn Fn() -> Result<(String, String), HoistError>,
    /// `CLOUDFLARE_ACCOUNT_ID`.
    pub account: Option<String>,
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
            let secrets = secrets(t, default, &raw.stores).map_err(bad)?;
            targets.push(Target { place, secrets });
        }
        if targets.is_empty() {
            return Err(bad(
                "no [[target]]; see hoist/examples/sync.toml for one of each type".into(),
            ));
        }
        Ok(SyncFile {
            stores: raw.stores,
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
        Store::Command { command } => {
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
            "no Cloudflare account id: add `account` or set CLOUDFLARE_ACCOUNT_ID".into(),
        )),
        (None, env) => named("CLOUDFLARE_ACCOUNT_ID", env),
        (own, _) => named("account", own),
    };
    Ok(match t.kind {
        Kind::Github => {
            let (owner, name) = match &t.repo {
                Some(r) if REPO.is_match(r) => {
                    let (o, n) = r.split_once('/').unwrap_or((r, ""));
                    (o.to_string(), n.to_string())
                }
                Some(_) => return bad("`repo` is not owner/name".into()),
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
) -> Result<Vec<SecretRef>, String> {
    let mut out: Vec<SecretRef> = Vec::new();
    for (i, s) in t.secrets.iter().enumerate() {
        // By position until the text is known to be a name: a pasted value is never echoed.
        let nth = i + 1;
        let (name, key, store) = match s {
            RawSecret::Name(n) => (n, n, None),
            RawSecret::Mapped(m) => (&m.name, m.key.as_ref().unwrap_or(&m.name), m.store.as_ref()),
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
        if out.iter().any(|s| &s.name == name) {
            return Err(format!("secret `{name}` is listed twice"));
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
        out.push(SecretRef {
            name: name.clone(),
            key: key.clone(),
            store: store.clone(),
        });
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
            (HEAD.to_string(), "no [[target]]"),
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
