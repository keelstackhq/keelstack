//! `hoist sync plan|check|apply` (spec §19): `sync.toml` says which resources must exist, which
//! secrets belong where and which store holds their values; hoist shows the difference and makes it
//! so. `rotate` replaces a value everywhere, `import` writes down what already exists. No provider
//! gives a secret back, so a state file with keyed hashes says what this computer pushed last.

mod access;
pub mod config;
pub mod envfile;
mod import;
pub mod infra;
mod overview;
pub mod remote;
mod rotate;
pub mod state;
pub mod store;

use crate::auth::Secret;
use crate::cli::{SyncArgs, SyncCommand};
use crate::config::SecretScope;
use crate::error::HoistError;
use crate::http::{Http, Service};
use crate::ops::check::exit_code;
use crate::org::{confirm, mark_declined};
use crate::report::{Action, HumanStep, Item, Report};
use crate::timeutil::{format_rfc3339, now_secs};
use access::Clients;
use config::{Access, Defaults, FILE, Managed, Place, SecretRef, SyncFile, Target};
use infra::{Made, Resource};
use remote::{Failure, Found, Listing};
use state::{Entry, State};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The credentials hoist itself works with: never a value of an `env` store, never passed to a
/// store's tool.
pub(crate) const OWN_CREDENTIALS: [&str; 6] = [
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "GH_PAT",
    "CLOUDFLARE_API_TOKEN",
    "CLOUDFLARE_ACCOUNT_ID",
    "FLY_API_TOKEN",
];

/// The tool behind a GitHub secret that hoist's other commands write: `import` notes it as
/// `managed_by`, so `rotate` never replaces it (the stack's own credentials, spec §8, §15 and §17).
fn manager(place: &Place, name: &str) -> Option<&'static str> {
    let Place::Github { environment, .. } = place else {
        return None;
    };
    match name {
        "CLOUDFLARE_API_TOKEN" | "CLOUDFLARE_ACCOUNT_ID" | crate::desired::TAG_KEY_SECRET => {
            Some("hoist apply")
        }
        "SOPS_AGE_KEY" => Some("hoist secrets grant"),
        "BOSUN_APP_KEY" | "BOSUN_SIGNER_KEY" => Some("hoist secrets set"),
        // The key of the CI review; anywhere else it is an app's own.
        "ANTHROPIC_API_KEY" if environment.as_deref() == Some("review") => {
            Some("hoist secrets set")
        }
        name if OWN_CREDENTIALS.contains(&name) => Some("hoist secrets set"),
        _ => None,
    }
}

/// The folder with one folder per project (spec §19.10).
const PROJECTS: &str = "projects";

/// Values by store and key; a missing key is absent.
type Values = HashMap<(String, String), Secret>;

/// What this `apply` makes before it writes secrets.
#[derive(Default)]
struct Coming {
    /// State keys of targets that do not exist yet, but will.
    places: BTreeSet<String>,
    /// Values no store has yet, by store and key: how hoist makes each, or why it does not.
    values: BTreeMap<(String, String), Result<String, String>>,
}

/// One target with what its provider said.
struct Scope<'a> {
    target: &'a Target,
    http: Option<Http>,
    found: Found,
}

enum What<'a> {
    Set(&'a SecretRef),
    /// No longer in sync.toml, but pushed by hoist before.
    Delete(String),
}

/// One write of `apply`.
struct Change<'a> {
    scope: usize,
    what: What<'a>,
}

impl Change<'_> {
    fn id(&self) -> (usize, bool, String) {
        match &self.what {
            What::Set(s) => (self.scope, true, s.name.clone()),
            What::Delete(name) => (self.scope, false, name.clone()),
        }
    }
}

#[derive(Default)]
struct Plan<'a> {
    items: Vec<Item>,
    changes: Vec<Change<'a>>,
    /// Scopes whose Fly machines may still run old values.
    deploys: BTreeSet<usize>,
    /// Something `apply` cannot do: it then writes nothing at all.
    blocked: bool,
}

impl Plan<'_> {
    /// Which secrets the changes are about, to compare two plans.
    fn wanted(&self) -> BTreeSet<(usize, bool, String)> {
        self.changes.iter().map(Change::id).collect()
    }
}

fn agent_session() -> bool {
    ["CLAUDECODE", "CLAUDE_CODE_REMOTE"]
        .iter()
        .any(|n| std::env::var_os(n).is_some_and(|v| !v.is_empty()))
}

pub fn run(dir: &Path, command: &SyncCommand, verbose: bool) -> Result<Report, HoistError> {
    let (name, args) = match command {
        SyncCommand::Plan { args } => ("sync plan", args),
        SyncCommand::Check { args } => ("sync check", args),
        SyncCommand::Apply { args, .. } => ("sync apply", args),
        SyncCommand::Rotate {
            names,
            file,
            stdin,
            yes,
        } => return rotate::run(dir, names, file.as_deref(), (*stdin, *yes), verbose),
        SyncCommand::Import {
            args,
            matching,
            repo,
            fly_org,
            write,
        } => {
            let only = import::Only {
                targets: &args.target,
                matching,
                repo: repo.as_deref(),
                fly_orgs: fly_org,
            };
            return import::run(dir, args.file.as_deref(), &only, *write, verbose);
        }
        SyncCommand::Overview { fly_org, write } => {
            return overview::run(dir, fly_org, *write, verbose);
        }
    };
    let agent = agent_session();
    if let (true, SyncCommand::Apply { .. }) = (agent, command) {
        return Ok(owner_only(name));
    }
    let path = dir.join(args.file.as_deref().unwrap_or(Path::new(FILE)));
    let file = load(&path)?;
    let (targets, resources) = picked(&file, args)?;
    let state_path = state::path_for(&path)?;
    let mut state = State::load(&state_path)?;
    let dir = folder(&path);
    // An agent never makes hoist read a value: its plan compares names only (D-010).
    let mut values = match agent {
        true => None,
        false => Some(read_values(&file, &targets, &resources, &dir)?),
    };
    let applying = matches!(command, SyncCommand::Apply { .. });
    // `apply` needs the tokens; without one a plan says `unknown`.
    let clients = Clients::new(&[&file], &dir, applying, verbose);
    let client = |got: Result<Http, HoistError>| match got {
        Err(e) if applying => Err(e),
        Err(e) => Ok(Err(e.to_string())),
        Ok(http) => Ok(Ok(http)),
    };
    let mut made = Vec::new();
    for resource in resources {
        let (http, items) = match client(clients.get(resource.service()))? {
            Err(why) => (None, vec![resource.item(Action::Unknown, why)]),
            Ok(http) => {
                let items = infra::read(&http, resource, values.as_ref());
                (Some(http), items)
            }
        };
        made.push(Made {
            resource,
            http,
            items,
        });
    }
    let mut scopes = Vec::new();
    for target in targets {
        let (http, found) = match client(clients.get(remote::service(&target.place)))? {
            Err(why) => (None, Found::Unknown(why)),
            Ok(http) => {
                let found = remote::read(&http, &target.place);
                (Some(http), found)
            }
        };
        scopes.push(Scope {
            target,
            http,
            found,
        });
    }
    let coming = coming(&file, &scopes, &made, values.as_ref());
    let mut plan = make_plan(&scopes, values.as_ref(), &state, &coming);
    plan.items
        .extend(made.iter().flat_map(|m| m.items.iter().cloned()));
    plan.items.extend(new_secrets(&scopes, &coming));
    if args.target.is_empty() {
        plan.items.extend(gone_targets(&file, &state));
    }
    let mut failed = Vec::new();
    let mut declined = false;
    let mut human_steps = Vec::new();
    if let (SyncCommand::Apply { yes, prune, .. }, Some(known)) = (command, &mut values) {
        let resource_items = || made.iter().flat_map(|m| &m.items);
        let unread = scopes
            .iter()
            .any(|s| matches!(s.found, Found::Unknown(_)) && !only_looked_at(s.target, &state))
            || resource_items().any(|i| i.action == Action::Unknown);
        let blocked = plan.blocked || resource_items().any(|i| i.action == Action::Drift);
        plan.changes
            .retain(|c| *prune || matches!(c.what, What::Set(_)));
        if blocked || unread {
            let mut report = finish(name, plan.items, Vec::new());
            // Never `in sync`: an unreadable place alone would be exit 0.
            report.exit_code = 1;
            report.hint = Some(
                "nothing was written: fix the items above, or pick the targets that work with \
                 --target\n"
                    .into(),
            );
            return Ok(report);
        }
        // Else the values would be stored and the machines keep the old ones.
        if let (Some(why), true) = (
            crate::fly::missing(),
            restarts(&plan, &scopes).next().is_some(),
        ) {
            return Err(HoistError::Usage(format!("{why}; nothing was written")));
        }
        let lines = describe(&plan, &scopes);
        if !lines.is_empty() {
            declined = !yes && !confirm("hoist sync apply", &lines)?;
        }
        if !lines.is_empty() && !declined {
            failed = prepare(&file, &dir, &made, &scopes, &coming)?;
            let wanted = plan.wanted();
            let deploys = std::mem::take(&mut plan.deploys);
            *known = read_values(
                &file,
                &scopes.iter().map(|s| s.target).collect::<Vec<_>>(),
                &made.iter().map(|m| m.resource).collect::<Vec<_>>(),
                &dir,
            )?;
            for m in &mut made {
                if let Some(http) = &m.http {
                    m.items = infra::read(http, m.resource, Some(&*known));
                }
            }
            for s in &mut scopes {
                if let (Found::Absent(_), Some(http)) = (&s.found, &s.http) {
                    s.found = remote::read(http, &s.target.place);
                }
            }
            // What was made changes no secret; the second plan only has the new values in it.
            let mut changes = make_plan(&scopes, Some(known), &state, &Coming::default()).changes;
            changes.retain(|c| wanted.contains(&c.id()));
            // After a failure the rest is still to be made.
            let mut after = match failed.is_empty() {
                true => Coming::default(),
                false => coming,
            };
            after.values.retain(|id, _| !known.contains_key(id));
            if failed.is_empty() {
                let mut writer = Writer {
                    values: known,
                    state: &mut state,
                    path: &state_path,
                    dir: &dir,
                    failed: Vec::new(),
                };
                writer.write_all(&mut scopes, &changes, &deploys)?;
                failed = writer.failed;
                human_steps = after_steps(&scopes, &changes, &failed);
            }
            plan = make_plan(&scopes, Some(known), &state, &after);
            plan.items.extend(new_secrets(&scopes, &after));
            plan.items
                .extend(made.iter().flat_map(|m| m.items.iter().cloned()));
            if args.target.is_empty() {
                plan.items.extend(gone_targets(&file, &state));
            }
        }
    }
    human_steps.extend(deploy_steps(&scopes));
    let mut items = plan.items;
    // The failure says more than the re-read's `create` or `update`.
    items.retain(|i| {
        !failed
            .iter()
            .any(|f: &Item| (&f.area, &f.kind, &f.key) == (&i.area, &i.kind, &i.key))
    });
    items.extend(failed);
    if declined {
        mark_declined(&mut items);
    }
    let mut report = finish(name, items, human_steps);
    if let SyncCommand::Plan { .. } = command {
        report.exit_code = 0;
    }
    if declined {
        report.exit_code = report.exit_code.max(1);
    }
    if agent {
        report.hint = Some(
            "agent session: hoist read no value, so it compared names only. The owner runs \
             `hoist sync plan` and `hoist sync apply`\n"
                .into(),
        );
    }
    Ok(report)
}

fn finish(command: &str, mut items: Vec<Item>, human_steps: Vec<HumanStep>) -> Report {
    items.sort_by(|a, b| (&a.area, &a.kind, &a.key).cmp(&(&b.area, &b.kind, &b.key)));
    Report {
        command: command.into(),
        exit_code: exit_code(&items),
        items,
        human_steps,
        text: None,
        hint: None,
    }
}

fn owner_only(command: &str) -> Report {
    let step = HumanStep {
        id: "owner-only".into(),
        title: format!("run `hoist {command}` yourself, not in an agent session"),
        url: String::new(),
        status: "pending".into(),
    };
    let mut report = finish(command, Vec::new(), vec![step]);
    report.exit_code = 2;
    report
}

fn folder(file: &Path) -> PathBuf {
    match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// `dir` without links and `..`, also when its last parts do not exist yet.
fn real(dir: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(dir) {
        return Some(real);
    }
    let up = real(dir.parent()?)?;
    match dir.file_name() {
        Some(name) => Some(up.join(name)),
        None => up.parent().map(Path::to_path_buf),
    }
}

/// The folder of all projects and the project's name when the sync file `path` is in
/// `projects/<name>/` of a repo that holds all projects (spec §19.10), however the path is written.
/// That repo is not the project's own. A checkout in a folder that happens to be called `projects`
/// is a repo itself, so it is not meant.
fn central(path: &Path) -> Option<(PathBuf, String)> {
    let within = |mut dir: PathBuf| loop {
        if dir.join(".git").exists() {
            return None;
        }
        let all = dir.parent()?.to_path_buf();
        if all.file_name().is_some_and(|n| n == PROJECTS) {
            let name = dir.file_name()?.to_string_lossy().into_owned();
            return Some((all, name));
        }
        dir = all;
    };
    let path = std::path::absolute(path).ok()?;
    // The file may be a link too, and a link may lead into the folder or out of it.
    let target = std::fs::canonicalize(&path).ok();
    let mut written = PathBuf::new();
    for part in folder(&path).components() {
        match part {
            std::path::Component::ParentDir => {
                written.pop();
            }
            part => written.push(part),
        }
    }
    let dirs = [
        real(&folder(&path)),
        target.map(|t| folder(&t)),
        Some(written),
    ];
    dirs.into_iter().flatten().find_map(within)
}

/// Every `<all>/<name>/sync.toml`, by name.
fn projects(all: &Path) -> Result<Vec<(String, PathBuf)>, HoistError> {
    let io = |e: std::io::Error| HoistError::Io(format!("{}: {}", all.display(), e.kind()));
    let mut out = Vec::new();
    for entry in std::fs::read_dir(all).map_err(io)? {
        let entry = entry.map_err(io)?;
        let path = entry.path().join(FILE);
        if path.is_file() {
            out.push((entry.file_name().to_string_lossy().into_owned(), path));
        }
    }
    out.sort();
    Ok(out)
}

/// The project's repo when its sync file names none.
fn origin(path: &Path) -> Result<(String, String), HoistError> {
    if central(path).is_some() {
        return Err(HoistError::Config {
            file: path.display().to_string(),
            message: "name the project's repo: add `repo = \"owner/name\"` at the top of the file \
                      (`origin` is the repo that holds all projects)"
                .into(),
        });
    }
    crate::repo::git::read_repo_local(&folder(path)).map(|(r, _)| (r.owner, r.name))
}

fn account_id() -> Option<String> {
    let id = std::env::var("CLOUDFLARE_ACCOUNT_ID").ok()?;
    Some(id.trim().to_string()).filter(|v| !v.is_empty())
}

/// What `projects/cloudflare.toml` declares for every project beside it (spec §19.11).
fn shared_access(path: &Path) -> Result<Access, HoistError> {
    let Some((all, _)) = central(path) else {
        return Ok(Access::default());
    };
    let path = all.join(config::CLOUDFLARE);
    let file = path.display().to_string();
    match std::fs::read_to_string(&path) {
        Ok(text) => Access::parse(&text, &file),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Access::default()),
        Err(e) => Err(HoistError::Io(format!("{file}: {}", e.kind()))),
    }
}

fn load(path: &Path) -> Result<SyncFile, HoistError> {
    let file = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|e| HoistError::Config {
        file: file.clone(),
        message: format!(
            "cannot read the sync file ({}); create it (see hoist/examples/sync.toml) or pass \
             --file PATH",
            e.kind()
        ),
    })?;
    parse(&text, path)
}

/// `text` as the sync file at `path`.
fn parse(text: &str, path: &Path) -> Result<SyncFile, HoistError> {
    let file = path.display().to_string();
    let defaults = Defaults {
        repo: &|| origin(path),
        account: account_id(),
        cloudflare: shared_access(path)?,
        wrangler: &|rel| wrangler(&folder(path).join(rel)),
    };
    let parsed = SyncFile::parse(text, &file, &defaults)?;
    refuse_repo_secrets(&parsed, path, &file)?;
    refuse_two_owners(&parsed, path, &file)?;
    Ok(parsed)
}

fn wrangler(path: &Path) -> Result<serde_json::Value, HoistError> {
    let file = path.display().to_string();
    let bad = |message: String| HoistError::Config {
        file: file.clone(),
        message,
    };
    let text = std::fs::read_to_string(path)
        .map_err(|e| bad(format!("cannot read the wrangler config ({})", e.kind())))?;
    // Neither message quotes the file: it may hold `vars`.
    match path.extension().is_some_and(|e| e == "toml") {
        true => toml::from_str(&text).map_err(|_| bad("invalid TOML".into())),
        false => jsonc_parser::parse_to_serde_value(&text, &Default::default())
            .map_err(|_| bad("invalid JSONC".into())),
    }
}

/// A bucket's rules and access key are declared in hoist.toml (spec §6.2) or here, not in both.
fn refuse_two_owners(parsed: &SyncFile, path: &Path, file: &str) -> Result<(), HoistError> {
    let dir = folder(path);
    if !dir.join("hoist.toml").is_file() {
        return Ok(());
    }
    let own = crate::config::load_root(&dir)?.cloudflare.r2;
    let Some(bucket) = own.and_then(|r| r.bucket) else {
        return Ok(());
    };
    let both = parsed.resources.iter().any(|r| match &r.kind {
        infra::Kind::R2 {
            settings,
            credentials,
        } => {
            r.name == bucket
                && (credentials.is_some() || **settings != infra::plain_bucket(&bucket))
        }
        _ => false,
    });
    match both {
        true => Err(HoistError::Config {
            file: file.to_string(),
            message: format!(
                "hoist.toml `[cloudflare.r2]` already sets up bucket `{bucket}`; keep its rules and \
                 access key in one of the two files"
            ),
        }),
        false => Ok(()),
    }
}

/// `[github] secret_scope = "environment"` keeps this repo's secrets out of the repository
/// (spec §8.6); sync.toml must not put them back there.
fn refuse_repo_secrets(parsed: &SyncFile, path: &Path, file: &str) -> Result<(), HoistError> {
    let dir = folder(path);
    let scoped = dir.join("hoist.toml").is_file()
        && crate::config::load_root(&dir)?.github.secret_scope == SecretScope::Environment;
    if !scoped {
        return Ok(());
    }
    let Ok((own, _)) = crate::repo::git::read_repo_local(&dir) else {
        return Ok(());
    };
    let here = |t: &&Target| {
        matches!(&t.place, Place::Github { owner, name, environment: None, .. }
            if owner.eq_ignore_ascii_case(&own.owner) && name.eq_ignore_ascii_case(&own.name))
    };
    match parsed.targets.iter().find(here) {
        Some(t) => Err(HoistError::Config {
            file: file.to_string(),
            message: format!(
                "{}: hoist.toml has `secret_scope = \"environment\"`, so this repo gets no \
                 repository secrets; add `environment = \"...\"` to the target",
                t.place.id()
            ),
        }),
        None => Ok(()),
    }
}

fn picked<'f>(
    file: &'f SyncFile,
    args: &SyncArgs,
) -> Result<(Vec<&'f Target>, Vec<&'f Resource>), HoistError> {
    for want in &args.target {
        if !file.targets.iter().any(|t| t.place.picked_by(want))
            && !file.resources.iter().any(|r| r.picked_by(want))
        {
            let ids: Vec<String> = file
                .resources
                .iter()
                .map(Resource::id)
                .chain(file.targets.iter().map(|t| t.place.id()))
                .collect();
            return Err(HoistError::Usage(format!(
                "--target {want}: no such target; this file has {}",
                ids.join(", ")
            )));
        }
    }
    let all = args.target.is_empty();
    Ok((
        file.targets
            .iter()
            .filter(|t| all || args.target.iter().any(|w| t.place.picked_by(w)))
            .collect(),
        file.resources
            .iter()
            .filter(|r| all || args.target.iter().any(|w| r.picked_by(w)))
            .collect(),
    ))
}

/// Every value the picked targets and resources need; each store is read once.
fn read_values(
    file: &SyncFile,
    targets: &[&Target],
    resources: &[&Resource],
    dir: &Path,
) -> Result<Values, HoistError> {
    let mut wanted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for s in targets.iter().flat_map(|t| &t.secrets) {
        wanted
            .entry(s.store.clone())
            .or_default()
            .insert(s.key.clone());
    }
    for c in resources.iter().filter_map(|r| r.credentials()) {
        for (store, key) in c.refs() {
            wanted.entry(store).or_default().insert(key);
        }
    }
    let mut out = Values::new();
    for (name, keys) in &wanted {
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        for (key, value) in store::read(name, &file.stores[name], dir, &keys)? {
            out.insert((name.to_string(), key), value);
        }
    }
    Ok(out)
}

/// What `apply` will make, from what was read. A new value never replaces one that is in use: the
/// store may have lost it, and data may be encrypted with it.
fn coming(file: &SyncFile, scopes: &[Scope], made: &[Made], values: Option<&Values>) -> Coming {
    let mut out = Coming::default();
    for s in scopes {
        let brought = made
            .iter()
            .any(|m| m.resource.brings(&s.target.place) && creates(m));
        if brought {
            out.places.insert(s.target.place.state_key());
        }
    }
    let Some(values) = values else {
        return out;
    };
    let mut add = |id: (String, String), how: String| {
        if values.contains_key(&id) {
            return;
        }
        let uses = |s: &&SecretRef| (&s.store, &s.key) == (&id.0, &id.1);
        let live = scopes.iter().find_map(|scope| {
            let Found::Listed(live) = &scope.found else {
                return None;
            };
            let s = scope.target.secrets.iter().find(uses)?;
            live.contains_key(&s.name)
                .then(|| format!("{}/{}", scope.target.place.id(), s.name))
        });
        let left_out = file.targets.iter().find(|t| {
            t.secrets.iter().any(|s| uses(&s))
                && !scopes
                    .iter()
                    .any(|s| s.target.place.state_key() == t.place.state_key())
        });
        let made = match (live, left_out) {
            (Some(at), _) => Err(format!(
                "{at} has a value, but store `{}` has none for `{}`; put the value in use there, \
                 or run `hoist sync rotate {}` to replace it with a new one",
                id.0, id.1, id.1
            )),
            (None, Some(t)) => Err(format!(
                "hoist would make a new value, but {} uses it too; run without --target",
                t.place.id()
            )),
            (None, None) => Ok(how),
        };
        out.values.insert(id, made);
    };
    for s in scopes.iter().flat_map(|s| &s.target.secrets) {
        if let Some(g) = s.generate {
            add((s.store.clone(), s.key.clone()), g.describe());
        }
    }
    for m in made.iter().filter(|m| m.mints()) {
        for id in m.resource.credentials().iter().flat_map(|c| c.refs()) {
            add(
                id,
                format!("the access key of R2 bucket `{}`", m.resource.name),
            );
        }
    }
    out
}

fn creates(m: &Made) -> bool {
    m.items.iter().any(|i| i.action == Action::Create)
}

/// The secrets hoist generates, once per store key.
fn generated<'a>(
    scopes: &'a [Scope],
    coming: &'a Coming,
) -> impl Iterator<Item = (&'a SecretRef, infra::Generate, &'a Result<String, String>)> {
    let mut seen = BTreeSet::new();
    scopes
        .iter()
        .flat_map(|s| &s.target.secrets)
        .filter_map(move |s| {
            let how = coming.values.get(&(s.store.clone(), s.key.clone()))?;
            let g = s.generate?;
            seen.insert((&s.store, &s.key)).then_some((s, g, how))
        })
}

fn new_secrets(scopes: &[Scope], coming: &Coming) -> Vec<Item> {
    generated(scopes, coming)
        .map(|(s, g, how)| match how {
            Ok(_) => infra::new_secret(s, g, Action::Create, None),
            Err(why) => infra::new_secret(s, g, Action::Drift, Some(why.clone())),
        })
        .collect()
}

/// Before any secret goes out: the resources, then the new values, each kept in its store first.
/// The items that failed; what comes after one is not tried.
fn prepare(
    file: &SyncFile,
    dir: &Path,
    made: &[Made],
    scopes: &[Scope],
    coming: &Coming,
) -> Result<Vec<Item>, HoistError> {
    // A GET, so a token without the permission stops the run before the first write.
    let mint = made.iter().find(|m| m.mints());
    let groups = match mint.and_then(|m| m.http.as_ref()) {
        Some(http) => crate::r2::permission_groups(http)?,
        None => Vec::new(),
    };
    for m in made {
        if let Err(item) = m.make() {
            return Ok(vec![*item]);
        }
    }
    for m in made.iter().filter(|m| m.mints()) {
        let keep = |name: &str, pairs: &[(String, Secret)]| {
            store::put(name, &file.stores[name], dir, pairs)
        };
        if let Err(item) = m.mint(&groups, keep) {
            return Ok(vec![*item]);
        }
    }
    for (s, g, how) in generated(scopes, coming) {
        if how.is_err() {
            continue;
        }
        let pair = [(s.key.clone(), g.value()?)];
        if let Err(e) = store::put(&s.store, &file.stores[&s.store], dir, &pair) {
            let why = format!("failed: {e}");
            return Ok(vec![infra::new_secret(s, g, Action::Drift, Some(why))]);
        }
    }
    Ok(Vec::new())
}

/// A target only your own deploy makes: the rest of the file does not wait for it.
fn waits(place: &Place) -> bool {
    matches!(place, Place::Worker { .. })
}

fn item(place: &Place, name: &str, action: Action, reason: impl Into<String>) -> Item {
    let (area, kind) = place.item_kind();
    Item {
        area: area.into(),
        kind: kind.into(),
        key: format!("{}/{name}", place.label()),
        action,
        reason: reason.into(),
        source: FILE.into(),
        verify: None,
    }
}

/// An item about the target itself.
fn target_item(place: &Place, action: Action, reason: impl Into<String>) -> Item {
    Item {
        area: place.item_kind().0.into(),
        kind: "sync-target".into(),
        key: place.label(),
        ..item(place, "", action, reason)
    }
}

/// A secret of another tool: there or not, and never a change of `apply`.
fn managed_item(place: &Place, m: &Managed, live: &Listing) -> Item {
    let (action, why) = match live.get(&m.name) {
        Some(l) if !l.plain => (Action::Ok, format!("present; `{}` manages it", m.by)),
        Some(_) => (
            Action::Drift,
            format!("a plain-text variable has this name; `{}` manages it", m.by),
        ),
        None => (
            Action::Drift,
            format!("missing; `{}` puts it there, not `hoist sync`", m.by),
        ),
    };
    item(place, &m.name, action, why)
}

/// Whether `apply` has nothing to write, delete or restart at the target, whatever is there: only
/// secrets of other tools, or none. Then its place stops no other write.
fn only_looked_at(target: &Target, state: &State) -> bool {
    let known = state.targets.get(&target.place.state_key());
    target.secrets.is_empty()
        && known.is_none_or(|t| !t.staged && t.secrets.keys().all(|n| target.lists(n)))
}

/// What differs, from what was read; no request and no write. `values` is `None` when hoist must
/// not read any.
fn make_plan<'a>(
    scopes: &[Scope<'a>],
    values: Option<&Values>,
    state: &State,
    coming: &Coming,
) -> Plan<'a> {
    let mut plan = Plan::default();
    let empty = Listing::new();
    for (i, scope) in scopes.iter().enumerate() {
        let Scope { target, found, .. } = scope;
        let place = &target.place;
        let live = match found {
            Found::Listed(live) => live,
            Found::Absent(_) if coming.places.contains(&place.state_key()) => &empty,
            Found::Absent(why) if waits(place) => {
                plan.items.push(target_item(place, Action::Pending, why));
                continue;
            }
            Found::Absent(why) | Found::Blocked(why) => {
                plan.blocked |= !only_looked_at(target, state);
                plan.items.push(target_item(place, Action::Drift, why));
                continue;
            }
            Found::Unknown(why) => {
                plan.items.push(target_item(place, Action::Unknown, why));
                continue;
            }
        };
        let key = place.state_key();
        let known = state.targets.get(&key);
        for s in &target.secrets {
            let entry = known.and_then(|t| t.secrets.get(&s.name));
            let (action, reason) = judge(s, live, entry, values, state, &key, coming);
            match action {
                Action::Create | Action::Update => plan.changes.push(Change {
                    scope: i,
                    what: What::Set(s),
                }),
                Action::Drift => plan.blocked = true,
                _ => {}
            }
            plan.items.push(item(place, &s.name, action, reason));
        }
        plan.items
            .extend(target.managed.iter().map(|m| managed_item(place, m, live)));
        let Some(known) = known else { continue };
        // Another tool's secret now: never hoist's to delete.
        let kept = |name: &String| target.lists(name);
        for name in known.secrets.keys().filter(|n| !kept(n)) {
            if let Some(there) = live.get(name) {
                if known.secrets[name].marker != there.marker {
                    // Someone else's value now, or never surely hoist's: not hoist's to delete.
                    plan.items.push(item(
                        place,
                        name,
                        Action::Unknown,
                        "no longer in sync.toml; hoist wrote to it, but it may hold a value from \
                         elsewhere now, so hoist leaves it. Delete it at the provider if nothing \
                         uses it",
                    ));
                    continue;
                }
                plan.items.push(item(
                    place,
                    name,
                    Action::Drift,
                    "pushed by hoist, no longer in sync.toml; `hoist sync apply --prune` deletes it",
                ));
                plan.changes.push(Change {
                    scope: i,
                    what: What::Delete(name.clone()),
                });
            }
        }
        if known.staged && matches!(place, Place::Fly { deploy: true, .. }) {
            plan.deploys.insert(i);
            plan.items.push(target_item(
                place,
                Action::Update,
                "secrets are stored, but the machines may still run the old values; apply runs \
                 `fly secrets deploy`",
            ));
        }
    }
    plan
}

fn judge(
    s: &SecretRef,
    live: &Listing,
    entry: Option<&Entry>,
    values: Option<&Values>,
    state: &State,
    target: &str,
    coming: &Coming,
) -> (Action, String) {
    let from = match s.key == s.name {
        true => format!("store `{}`", s.store),
        false => format!("store `{}`, key `{}`", s.store, s.key),
    };
    let there = live.get(&s.name);
    let Some(values) = values else {
        return match there {
            None if s.optional => (
                Action::Unknown,
                "missing, and optional; the store is not read in an agent session".into(),
            ),
            None => (Action::Create, format!("missing; value from {from}")),
            Some(_) => (
                Action::Unknown,
                "present; the value is not compared in an agent session".into(),
            ),
        };
    };
    let id = (s.store.clone(), s.key.clone());
    let Some(value) = values.get(&id) else {
        return match coming.values.get(&id) {
            Some(Ok(how)) => (Action::Create, format!("missing; gets {how}")),
            Some(Err(why)) => (Action::Drift, why.clone()),
            // Not hoist's yet, and it works: a store without its value is no reason to stop.
            None if there.is_some_and(|t| !t.plain) && entry.is_none() => (
                Action::Unknown,
                format!(
                    "exists, but {from} has no value for it, so hoist leaves it as it is; put the \
                     value there, or run `hoist sync rotate {}` for a new one",
                    s.key
                ),
            ),
            None if s.optional && there.is_none() => (
                Action::Ok,
                format!(
                    "optional, and not set; `hoist sync rotate {}` sets it",
                    s.key
                ),
            ),
            None => (Action::Drift, format!("no value in {from}; add it there")),
        };
    };
    let Some(there) = there else {
        return (Action::Create, format!("missing; value from {from}"));
    };
    if there.plain {
        return (
            Action::Update,
            format!("a plain-text variable has this name; it becomes a secret from {from}"),
        );
    }
    let Some(entry) = entry else {
        return (
            Action::Update,
            format!(
                "present, but this computer never pushed it, so its value is unknown; it gets the \
                 one from {from}"
            ),
        );
    };
    if !entry.confirmed() {
        return (
            Action::Update,
            format!("an earlier write was not confirmed; it gets the value from {from}"),
        );
    }
    if entry.hash != state.hash(target, &s.name, value) {
        return (
            Action::Update,
            format!("the value in {from} changed since {}", entry.at),
        );
    }
    if entry.marker != there.marker {
        return (
            Action::Update,
            format!(
                "changed outside hoist since {}; it gets the value from {from}",
                entry.at
            ),
        );
    }
    (Action::Ok, format!("as pushed at {}", entry.at))
}

/// Targets hoist pushed to that sync.toml no longer has: said, never touched.
fn gone_targets(file: &SyncFile, state: &State) -> Vec<Item> {
    let kept: BTreeSet<String> = file.targets.iter().map(|t| t.place.state_key()).collect();
    let gone = state
        .targets
        .iter()
        .filter(|(k, t)| !kept.contains(*k) && !t.secrets.is_empty());
    gone.map(|(key, t)| Item {
        area: "sync".into(),
        kind: "target".into(),
        key: key.clone(),
        action: Action::Unknown,
        reason: format!(
            "no longer in sync.toml; hoist pushed {} secret(s) there and leaves them. To delete \
             them, put the target back with `secrets = []` and run `hoist sync apply --prune`",
            t.secrets.len()
        ),
        source: "state".into(),
        verify: None,
    })
    .collect()
}

/// The lines of the question `apply` asks.
fn describe(plan: &Plan, scopes: &[Scope]) -> Vec<String> {
    // Resources and new values first, as they are made first.
    let first = ["r2_token", "new-secret"];
    let own = |i: &&Item| {
        matches!(i.action, Action::Create | Action::Update)
            && !plan.changes.iter().any(|c| match &c.what {
                What::Set(s) => {
                    let it = item(&scopes[c.scope].target.place, &s.name, Action::Ok, "");
                    (&it.kind, &it.key) == (&i.kind, &i.key)
                }
                What::Delete(_) => false,
            })
            && i.kind != "sync-target"
    };
    let mut made: Vec<&Item> = plan.items.iter().filter(own).collect();
    made.sort_by_key(|i| first.iter().position(|k| *k == i.kind).map_or(0, |n| n + 1));
    let mut lines: Vec<String> = made
        .iter()
        .map(|i| {
            format!(
                "{} {}/{} {}: {}",
                i.action.as_str(),
                i.area,
                i.kind,
                i.key,
                i.reason
            )
        })
        .collect();
    for c in &plan.changes {
        let place = &scopes[c.scope].target.place;
        lines.push(match &c.what {
            What::Delete(name) => format!("delete {}/{name}", place.id()),
            What::Set(s) => {
                let it = item(place, &s.name, Action::Ok, "");
                let found = plan
                    .items
                    .iter()
                    .find(|i| i.kind == it.kind && i.key == it.key);
                let (verb, why) = found.map_or(("write", ""), |i| (i.action.as_str(), &i.reason));
                format!("{verb} {}/{}: {why}", place.id(), s.name)
            }
        });
    }
    for scope in restarts(plan, scopes) {
        lines.push(format!(
            "restart the machines of {}",
            scope.target.place.id()
        ));
    }
    lines
}

/// The Fly apps whose machines `apply` restarts.
fn restarts<'a>(
    plan: &'a Plan,
    scopes: &'a [Scope<'a>],
) -> impl Iterator<Item = &'a Scope<'a>> + 'a {
    let restarted = |i: usize| {
        matches!(scopes[i].target.place, Place::Fly { deploy: true, .. })
            && (plan.deploys.contains(&i) || plan.changes.iter().any(|c| c.scope == i))
    };
    let all = scopes.iter().enumerate();
    all.filter(move |(i, _)| restarted(*i)).map(|(_, s)| s)
}

struct Writer<'a> {
    values: &'a Values,
    state: &'a mut State,
    path: &'a Path,
    dir: &'a Path,
    failed: Vec<Item>,
}

impl Writer<'_> {
    /// Target by target: write, read back, record, save. A failure of one target does not stop
    /// the others, and what was written before it stays recorded.
    fn write_all(
        &mut self,
        scopes: &mut [Scope],
        changes: &[Change],
        deploys: &BTreeSet<usize>,
    ) -> Result<(), HoistError> {
        // Before the first write: a state that cannot be saved would forget what was pushed.
        self.state.save(self.path)?;
        for (i, scope) in scopes.iter_mut().enumerate() {
            let mine: Vec<&What> = changes
                .iter()
                .filter(|c| c.scope == i)
                .map(|c| &c.what)
                .collect();
            if !mine.is_empty() || deploys.contains(&i) {
                self.write_target(scope, &mine)?;
            }
        }
        Ok(())
    }

    fn write_target(&mut self, scope: &mut Scope, whats: &[&What]) -> Result<(), HoistError> {
        let place = &scope.target.place;
        let Some(http) = &scope.http else {
            return Ok(());
        };
        let key = place.state_key();
        let changes: Vec<(&str, Option<&Secret>)> = whats
            .iter()
            .filter_map(|w| match w {
                What::Delete(name) => Some((name.as_str(), None)),
                What::Set(s) => {
                    let value = self.values.get(&(s.store.clone(), s.key.clone()))?;
                    Some((s.name.as_str(), Some(value)))
                }
            })
            .collect();
        if !changes.is_empty() {
            // Until the write is confirmed the values of these names are unknown.
            let now = format_rfc3339(now_secs());
            let known = self.state.targets.entry(key.clone()).or_default();
            let before = known.secrets.clone();
            for (name, value) in &changes {
                if value.is_some() {
                    let there = matches!(&scope.found, Found::Listed(l) if l.contains_key(*name));
                    let entry = Entry::pending(before.get(*name), there, &now);
                    known.secrets.insert(name.to_string(), entry);
                }
            }
            let was_staged = known.staged;
            known.staged |= matches!(place, Place::Fly { .. });
            self.state.save(self.path)?;
            let done = remote::write(http, place, &changes);
            scope.found = remote::read(http, place);
            let landed = |r: &Result<(), Failure>| r.as_ref().err().is_none_or(|f| f.maybe);
            if !done.iter().any(landed) {
                self.state.targets.entry(key.clone()).or_default().staged = was_staged;
            }
            for ((name, value), result) in changes.iter().zip(&done) {
                let known = self.state.targets.entry(key.clone()).or_default();
                if let Err(f) = result {
                    if !f.maybe {
                        // Nothing changed at the provider: what was known still holds.
                        match before.get(*name) {
                            Some(e) => known.secrets.insert(name.to_string(), e.clone()),
                            None => known.secrets.remove(*name),
                        };
                    }
                    let maybe = match f.maybe {
                        true => " (it may be stored all the same)",
                        false => "",
                    };
                    let why = format!("{}{maybe}", f.why);
                    self.failed
                        .push(item(place, name, Action::Drift, format!("failed: {why}")));
                    continue;
                }
                let entry = value.map(|v| match &scope.found {
                    Found::Listed(live) if live.contains_key(*name) => Entry {
                        hash: self.state.hash(&key, name, v),
                        marker: live[*name].marker.clone(),
                        at: now.clone(),
                    },
                    // Written, not seen: hoist's own, and written once more by the next apply.
                    _ => Entry::pending(before.get(*name), false, &now),
                });
                let known = self.state.targets.entry(key.clone()).or_default();
                match entry {
                    Some(e) => known.secrets.insert(name.to_string(), e),
                    None => known.secrets.remove(*name),
                };
            }
            self.state.save(self.path)?;
            if let Found::Unknown(why) | Found::Absent(why) | Found::Blocked(why) = &scope.found {
                // An `unknown` alone would be exit 0.
                self.failed.push(target_item(
                    place,
                    Action::Drift,
                    format!(
                        "written, but not confirmed: {why}. Run `hoist sync apply` again; it \
                         writes these secrets once more"
                    ),
                ));
            }
            if done.iter().any(Result::is_err) {
                // Half a change is not put live; `staged` keeps the restart for the next apply.
                return Ok(());
            }
        }
        if let Place::Fly { app, deploy } = place {
            let staged = self.state.targets.get(&key).is_some_and(|t| t.staged);
            if !staged {
                return Ok(());
            }
            let pairs: Vec<(&str, &Secret)> = changes
                .iter()
                .filter_map(|(n, v)| Some((*n, (*v)?)))
                .collect();
            // `deploy = false`: the app's own next deploy takes them.
            let result = match deploy {
                true => crate::fly::deploy(app, self.dir, &fly_config(self.path)?, &pairs),
                false => Ok(()),
            };
            match result {
                Ok(()) => {
                    self.state.targets.entry(key).or_default().staged = false;
                    self.state.save(self.path)?;
                }
                Err(why) => self.failed.push(target_item(
                    place,
                    Action::Drift,
                    format!(
                        "the secrets are stored, but the machines may still run the old values: \
                         {why}. Run `hoist sync apply` again"
                    ),
                )),
            }
        }
        Ok(())
    }
}

/// An own config folder for `fly`, next to the state (see [`crate::fly::deploy`]).
fn fly_config(state: &Path) -> Result<PathBuf, HoistError> {
    let dir = state
        .parent()
        .unwrap_or(Path::new("."))
        .with_file_name("fly-config");
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&dir)
        .map_err(|e| HoistError::Io(format!("cannot create {}: {}", dir.display(), e.kind())))?;
    Ok(dir)
}

/// The Workers that only your own deploy makes.
fn deploy_steps(scopes: &[Scope]) -> Vec<HumanStep> {
    let step = |s: &Scope| match &s.found {
        Found::Absent(why) if waits(&s.target.place) => Some(HumanStep {
            id: format!("deploy:{}", s.target.place.id()),
            title: why.clone(),
            url: String::new(),
            status: "pending".into(),
        }),
        _ => None,
    };
    scopes.iter().filter_map(step).collect()
}

/// Places where a stored value is not live yet, for the owner to know.
fn after_steps(scopes: &[Scope], changes: &[Change], failed: &[Item]) -> Vec<HumanStep> {
    let mut steps = Vec::new();
    for (i, scope) in scopes.iter().enumerate() {
        if !changes.iter().any(|c| c.scope == i) {
            continue;
        }
        let place = &scope.target.place;
        let label = format!("{}/", place.label());
        if failed.iter().any(|f| f.key.starts_with(&label)) {
            continue;
        }
        let title = match place {
            Place::Pages { project, .. } => {
                format!("Pages project {project} takes the new values with its next deployment")
            }
            Place::Fly { app, deploy: false } => {
                format!("Fly app {app} takes the new values with its next deploy")
            }
            _ => continue,
        };
        steps.push(HumanStep {
            id: format!("redeploy:{}", place.id()),
            title,
            url: String::new(),
            status: "confirm".into(),
        });
    }
    steps
}
