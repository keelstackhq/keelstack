//! `hoist sync import` (spec §19.9): what already exists at the providers, as entries for
//! `sync.toml`. GET only; it reads names, never a value (no provider shows one).

use super::access::Clients;
use super::config::{Access, Defaults, SyncFile, owner_name};
use super::infra::{self, Kind, Resource};
use super::remote::{self, Found, Listing};
use super::{
    Action, FILE, HoistError, Item, Path, Place, Report, Service, account_id, central, finish,
    folder, load, manager, origin, parse, projects, refuse_repo_secrets, shared_access, store,
    target_item,
};
use crate::http::{Fetched, Http, HttpError, seg};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{ArrayOfTables, DocumentMut, Item as Toml, Table, value};

const NAME: &str = "sync import";
/// More pages of buckets than this is a server that does not page.
const MAX_PAGES: usize = 1000;

/// What the command line picks.
#[derive(Default)]
pub struct Only<'a> {
    pub targets: &'a [String],
    pub matching: &'a [String],
    pub repo: Option<&'a str>,
    pub fly_orgs: &'a [String],
}

/// What exists at the providers. With `whole` it keeps everything in `resources`, `live` and
/// `domains`; else `resources` and `targets` hold what no file has.
pub(super) struct Finder<'a> {
    file: &'a SyncFile,
    /// The other projects of a central repo.
    others: Vec<SyncFile>,
    only: &'a [String],
    /// Lower case; a Cloudflare or Fly.io name must contain one of them (none: any name).
    matching: Vec<String>,
    /// A match is a whole word of the name: `matching` is the folder's name, not `--match`.
    words: bool,
    whole: bool,
    pub resources: Vec<Resource>,
    /// Places with the secret names `file` does not have for them.
    targets: Vec<(Place, Vec<String>)>,
    pub live: Vec<(Place, Listing)>,
    /// Host names by the [`Resource::unique`] or [`Place::state_key`] that serves them.
    pub domains: BTreeMap<String, Vec<String>>,
    pub zones: BTreeSet<String>,
    pub items: Vec<Item>,
}

/// The accounts and Fly.io organizations that `files`, `fly` and the environment name.
pub(super) fn scopes(files: &[&SyncFile], fly: &[String]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut orgs: BTreeSet<String> = fly.iter().cloned().collect();
    for f in files {
        orgs.extend(f.resources.iter().filter_map(|r| match &r.kind {
            Kind::FlyApp { org } => Some(org.clone()),
            _ => None,
        }));
    }
    if orgs.is_empty() {
        orgs.insert("personal".into());
    }
    (accounts_of(files), orgs)
}

/// The accounts that `files` name; the environment's too, unless they declare theirs.
pub(super) fn accounts_of(files: &[&SyncFile]) -> BTreeSet<String> {
    let declared = files.iter().filter_map(|f| f.cloudflare.account.clone());
    let mut accounts: BTreeSet<String> = declared.collect();
    if accounts.is_empty() {
        accounts.extend(account_id());
    }
    for f in files {
        accounts.extend(f.resources.iter().map(|r| r.account.clone()));
        accounts.extend(f.targets.iter().filter_map(|t| match &t.place {
            Place::Worker { account, .. } | Place::Pages { account, .. } => Some(account.clone()),
            _ => None,
        }));
    }
    accounts.remove("");
    accounts
}

pub fn run(
    dir: &Path,
    file: Option<&Path>,
    only: &Only,
    write: bool,
    verbose: bool,
) -> Result<Report, HoistError> {
    let path = dir.join(file.unwrap_or(Path::new(FILE)));
    let new = !path.exists();
    let repo = match only.repo {
        None => None,
        Some(r) => Some(
            owner_name(r).ok_or_else(|| HoistError::Usage("--repo is not owner/name".into()))?,
        ),
    };
    let file = match new {
        true => SyncFile {
            repo: repo.clone(),
            store: Some("main".into()),
            cloudflare: shared_access(&path)?,
            ..SyncFile::default()
        },
        false => load(&path)?,
    };
    if repo.is_some() && file.repo != repo {
        return Err(HoistError::Usage(format!(
            "--repo is for a new file; set `repo` in {}",
            path.display()
        )));
    }
    let mut others = Vec::new();
    let mut matching = only.matching.to_vec();
    let mut words = false;
    if let Some((all, own)) = central(&path) {
        if all.is_dir() {
            for (name, path) in projects(&all)? {
                if name != own {
                    others.push(load(&path)?);
                }
            }
        }
        if matching.is_empty() && only.targets.is_empty() {
            matching.push(own);
            words = true;
        }
    }
    let clients = Clients::new(&[&file], &folder(&path), false, verbose);
    let mut f = Finder::new(&file, only.targets);
    f.others = others;
    f.matching = matching.iter().map(|m| m.to_lowercase()).collect();
    f.words = words;
    if f.looks_at("github", &["github"]) {
        match (&file.repo, central(&path).is_some()) {
            (Some(repo), _) => f.github(repo, &path, &clients),
            (None, true) => f.unread("github", "repo", "add `repo = \"owner/name\"` (or --repo)"),
            // No GitHub repo here: nothing to look at.
            (None, false) => {
                if let Ok(repo) = origin(&path) {
                    f.github(&repo, &path, &clients);
                }
            }
        }
    }
    let (accounts, mut orgs) = scopes(&[&file], only.fly_orgs);
    if !only.fly_orgs.is_empty() {
        orgs = only.fly_orgs.iter().cloned().collect();
    }
    f.cloudflare(&accounts, &clients);
    f.fly(&orgs, &BTreeSet::new(), &clients);
    let account = file.cloudflare.account.clone().or_else(account_id);
    let Finder {
        resources,
        targets,
        mut items,
        ..
    } = f;

    // A project that has nothing yet still gets its file.
    let nothing = resources.is_empty() && targets.is_empty() && !(new && repo.is_some());
    let action = match write {
        true => Action::Create,
        false => Action::Drift,
    };
    let why = match write {
        true => "exists; added to sync.toml",
        false => "exists; not in sync.toml",
    };
    items.extend(resources.iter().map(|r| r.item(action, why)));
    for (place, names) in &targets {
        items.extend(names.iter().map(|n| super::item(place, n, action, why)));
    }
    let mut text = None;
    let mut hint: Option<String> = None;
    if !nothing {
        let old = match new {
            true => start(&path, only.repo),
            false => std::fs::read_to_string(&path)
                .map_err(|e| HoistError::Io(format!("{}: {}", path.display(), e.kind())))?,
        };
        let keyed = own_keys(&file, &targets);
        let (full, added) = add(&old, &file, &resources, &keyed, account.as_deref())?;
        // What `plan` would refuse is never written.
        let parsed = parse(&full, &path)?;
        if write {
            if new {
                std::fs::create_dir_all(folder(&path))
                    .map_err(|e| HoistError::Io(format!("{}: {}", path.display(), e.kind())))?;
            }
            crate::system::write_atomic(&path, &full)
                .map_err(|e| HoistError::Io(format!("{}: {}", path.display(), e.kind())))?;
            if new {
                store::put("main", &parsed.stores["main"], &folder(&path), &[])?;
            }
            hint = Some(
                "no provider shows a value, so hoist leaves these secrets as they are until the \
                 store has one: `hoist sync rotate NAME` sets a new one\n"
                    .into(),
            );
        } else {
            text = Some(match new {
                true => full,
                false => added,
            });
            hint = Some("`hoist sync import --write` adds this to sync.toml\n".into());
        }
    }
    let mut report = finish(NAME, items, Vec::new());
    report.exit_code = i32::from(!write && !nothing);
    report.text = text;
    if !matching.is_empty() && !matching.iter().any(String::is_empty) {
        let names = matching.join("`, `");
        let said = format!(
            "Cloudflare and Fly.io: only names with `{names}`{}; `--match TEXT` for others, \
             `--match \"\"` for all\n",
            if words { " as a whole word" } else { "" }
        );
        hint = Some(said + hint.as_deref().unwrap_or_default());
    }
    report.hint = hint.map(Into::into);
    Ok(report)
}

/// A first sync.toml.
fn start(path: &Path, repo: Option<&str>) -> String {
    let dir = std::path::absolute(folder(path)).unwrap_or_default();
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut name: String = name
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
        .collect();
    if name.is_empty() {
        name = "hoist".into();
    }
    let repo = repo.map_or_else(String::new, |r| format!("repo = \"{r}\"\n"));
    format!(
        "# What hoist keeps in sync: `hoist sync plan`, `hoist sync apply`. Names only, never a \
         value.\nversion = 1\n{repo}store = \"main\"\n\n# ~/.config/envvars/{name}, a file of `ee`. \
         Other stores: hoist/examples/sync.toml.\n[stores.main]\ntype = \"ee\"\nfile = \
         \"{name}\"\n"
    )
}

/// A place's secrets to add: name and store key.
type Keyed = (Place, Vec<(String, String)>);

/// The same name at two places may stand for two values, and nobody can see which: each place gets
/// a key of its own, so that one new value never replaces both. The owner joins them by hand.
fn own_keys(file: &SyncFile, targets: &[(Place, Vec<String>)]) -> Vec<Keyed> {
    let mut taken: BTreeSet<String> = file
        .targets
        .iter()
        .flat_map(|t| &t.secrets)
        .flat_map(|s| [s.name.clone(), s.key.clone()])
        .collect();
    let keys = file.resources.iter().filter_map(Resource::credentials);
    taken.extend(keys.flat_map(|c| c.keys()));
    let mut seen = BTreeSet::new();
    for name in targets.iter().flat_map(|(_, names)| names) {
        if !seen.insert(name) {
            taken.insert(name.clone());
        }
    }
    let mut used: BTreeSet<String> = seen.into_iter().chain(&taken).cloned().collect();
    let mut key = |place: &Place, name: &String| {
        if !taken.contains(name) {
            return name.clone();
        }
        // Letters, digits and `_` fit every store.
        let at: String = place
            .label()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .take(80)
            .collect();
        let base = format!("{name}__{}", at.to_ascii_uppercase());
        let mut key = base.clone();
        let mut n = 2;
        while !used.insert(key.clone()) {
            key = format!("{base}_{n}");
            n += 1;
        }
        key
    };
    targets
        .iter()
        .map(|(place, names)| {
            let names = names.iter().map(|n| (n.clone(), key(place, n))).collect();
            (place.clone(), names)
        })
        .collect()
}

fn entry(place: &Place, name: &str, key: &str) -> toml_edit::Value {
    if let Some(by) = manager(place, name) {
        let mut t = toml_edit::InlineTable::new();
        t.insert("name", name.into());
        t.insert("managed_by", by.into());
        return t.into();
    }
    if name == key {
        return name.into();
    }
    let mut t = toml_edit::InlineTable::new();
    t.insert("name", name.into());
    t.insert("key", key.into());
    t.into()
}

/// `old` with the new entries, and those entries alone.
fn add(
    old: &str,
    file: &SyncFile,
    resources: &[Resource],
    targets: &[Keyed],
    account: Option<&str>,
) -> Result<(String, String), HoistError> {
    let bad = |m: &str| HoistError::Config {
        file: FILE.into(),
        message: m.into(),
    };
    let mut doc: DocumentMut = old.parse().map_err(|_| bad("invalid TOML"))?;
    let mut alone = DocumentMut::new();
    let mut notes = String::new();
    let mut push = |list: &str, table: Table| -> Result<(), HoistError> {
        for d in [&mut doc, &mut alone] {
            d.entry(list)
                .or_insert(Toml::ArrayOfTables(ArrayOfTables::new()))
                .as_array_of_tables_mut()
                .ok_or_else(|| bad(&format!("write `{list}` as `[[{list}]]` tables first")))?
                .push(table.clone());
        }
        Ok(())
    };
    for r in resources {
        push("resource", resource_table(r, account))?;
    }
    let mut more = Vec::new();
    for (place, names) in targets {
        let at = file.targets.iter().position(|t| t.place == *place);
        match at {
            Some(i) => more.push((i, place, names)),
            None => push("target", target_table(place, names, account))?,
        }
    }
    for (i, place, names) in more {
        let list = doc["target"]
            .as_array_of_tables_mut()
            .and_then(|a| a.get_mut(i))
            .and_then(|t| t["secrets"].as_array_mut())
            .ok_or_else(|| bad("write `target` as `[[target]]` tables first"))?;
        let new: Vec<_> = names.iter().map(|(n, k)| entry(place, n, k)).collect();
        let shown: Vec<String> = new.iter().map(|v| v.to_string()).collect();
        list.extend(new);
        notes.push_str(&format!(
            "# add to `secrets` of {}: {}\n",
            place.id(),
            shown.join(", ")
        ));
    }
    Ok((doc.to_string(), format!("{notes}{alone}")))
}

fn resource_table(r: &Resource, account: Option<&str>) -> Table {
    let mut t = Table::new();
    t["type"] = value(r.type_name());
    t["name"] = value(&r.name);
    match &r.kind {
        Kind::FlyApp { org } => t["org"] = value(org),
        Kind::Pages { branch: Some(b) } => t["branch"] = value(b),
        _ => {}
    }
    own_account(&mut t, &r.account, account);
    t
}

fn own_account(t: &mut Table, account: &str, default: Option<&str>) {
    if !account.is_empty() && Some(account) != default {
        t["account"] = value(account);
    }
}

fn target_table(place: &Place, names: &[(String, String)], account: Option<&str>) -> Table {
    let mut t = Table::new();
    match place {
        Place::Github {
            owner,
            name,
            environment,
            ..
        } => {
            t["type"] = value("github");
            t["repo"] = value(format!("{owner}/{name}"));
            if let Some(e) = environment {
                t["environment"] = value(e);
            }
        }
        Place::Worker { account: a, name } => {
            t["type"] = value("cloudflare-worker");
            t["worker"] = value(name);
            own_account(&mut t, a, account);
        }
        Place::Pages {
            account: a,
            project,
            environment,
        } => {
            t["type"] = value("cloudflare-pages");
            t["project"] = value(project);
            t["environment"] = value(environment);
            own_account(&mut t, a, account);
        }
        Place::Fly { app, .. } => {
            t["type"] = value("fly");
            t["app"] = value(app);
        }
    }
    let names: toml_edit::Array = names.iter().map(|(n, k)| entry(place, n, k)).collect();
    t["secrets"] = value(names);
    t
}

/// Whether sync.toml would take these entries.
fn valid(resources: &[Resource], secret: Option<(&Place, &str)>) -> bool {
    const BASE: &str = "version = 1\nstore = \"s\"\n[stores.s]\ntype = \"dotenv\"\nfile = \"f\"\n";
    let none = SyncFile::default();
    let nothing = || Err(HoistError::Usage(String::new()));
    let defaults = Defaults {
        repo: &nothing,
        account: None,
        cloudflare: Access::default(),
        wrangler: &|_| Err(HoistError::Usage(String::new())),
    };
    let targets: Vec<Keyed> = secret
        .iter()
        .map(|(p, n)| ((*p).clone(), vec![(n.to_string(), n.to_string())]))
        .collect();
    add(BASE, &none, resources, &targets, None)
        .is_ok_and(|(text, _)| SyncFile::parse(&text, FILE, &defaults).is_ok())
}

/// Whether `word` is in `name` with no letter or digit right before or after it: project `app` has
/// `app-db` and not `whatsapp-db`.
fn has_word(name: &str, word: &str) -> bool {
    name.match_indices(word).any(|(at, _)| {
        let before = name[..at].chars().next_back();
        let after = name[at + word.len()..].chars().next();
        ![before, after]
            .into_iter()
            .flatten()
            .any(char::is_alphanumeric)
    })
}

impl<'a> Finder<'a> {
    fn new(file: &'a SyncFile, only: &'a [String]) -> Finder<'a> {
        Finder {
            file,
            others: Vec::new(),
            only,
            matching: Vec::new(),
            words: false,
            whole: false,
            resources: Vec::new(),
            targets: Vec::new(),
            live: Vec::new(),
            domains: BTreeMap::new(),
            zones: BTreeSet::new(),
            items: Vec::new(),
        }
    }

    /// One that keeps all it finds; `none` is an empty file.
    pub fn whole(none: &'a SyncFile) -> Finder<'a> {
        Finder {
            whole: true,
            ..Finder::new(none, &[])
        }
    }

    fn matches(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let has = |m: &String| match self.words {
            true => has_word(&name, m),
            false => name.contains(m),
        };
        self.matching.is_empty() || self.matching.iter().any(has)
    }

    /// Whether `--target` may pick something of this type.
    fn looks_at(&self, provider: &str, kinds: &[&str]) -> bool {
        let of = |w: &String| {
            w == provider || kinds.contains(&w.split_once('/').map_or(w.as_str(), |(k, _)| k))
        };
        self.only.is_empty() || self.only.iter().any(of)
    }

    /// Something that could not be read; the rest goes on.
    fn unread(&mut self, area: &str, key: &str, why: impl Into<String>) {
        self.items.push(Item {
            area: area.into(),
            kind: "sync-import".into(),
            key: key.into(),
            action: Action::Unknown,
            reason: why.into(),
            source: "live".into(),
            verify: None,
        });
    }

    fn client(&mut self, service: Service, area: &str, clients: &Clients) -> Option<Http> {
        clients
            .get(service)
            .map_err(|e| self.unread(area, area, e.to_string()))
            .ok()
    }

    fn resource(&mut self, kind: Kind, account: &str, name: &str) {
        if !self.matches(name) {
            return;
        }
        let r = Resource {
            kind,
            account: account.into(),
            name: name.into(),
            location: None,
        };
        if self.whole {
            self.resources.push(r);
            return;
        }
        let files = std::iter::once(self.file).chain(&self.others);
        if !(self.only.is_empty() || self.only.iter().any(|w| r.picked_by(w)))
            || files
                .flat_map(|f| &f.resources)
                .any(|o| o.unique() == r.unique())
        {
            return;
        }
        match valid(std::slice::from_ref(&r), None) {
            true => self.resources.push(r),
            false => self.items.push(r.item(
                Action::Unknown,
                "exists, but sync.toml cannot hold this name; left out",
            )),
        }
    }

    /// The secrets of one place that sync.toml does not list.
    fn place(&mut self, http: &Http, place: Place) {
        self.place_as(place, |place, whole| match whole {
            true => remote::list(http, place),
            false => remote::read(http, place),
        });
    }

    /// `read` gets the place and `whole`.
    fn place_as(&mut self, place: Place, read: impl FnOnce(&Place, bool) -> Found) {
        if !(self.only.is_empty() || self.only.iter().any(|w| place.picked_by(w))) {
            return;
        }
        if self.whole {
            match read(&place, true) {
                Found::Listed(live) => self.live.push((place, live)),
                Found::Absent(why) | Found::Blocked(why) | Found::Unknown(why) => {
                    self.items.push(target_item(&place, Action::Unknown, why));
                }
            }
            return;
        }
        let known = self
            .file
            .targets
            .iter()
            .find(|t| t.place.state_key() == place.state_key());
        // The file's own entry has options a new one lacks.
        let place = known.map_or(place, |t| t.place.clone());
        let live = match read(&place, false) {
            Found::Listed(live) => live,
            Found::Absent(why) | Found::Blocked(why) | Found::Unknown(why) => {
                self.items.push(target_item(&place, Action::Unknown, why));
                return;
            }
        };
        let theirs: Vec<_> = self
            .others
            .iter()
            .flat_map(|f| &f.targets)
            .filter(|t| t.place.state_key() == place.state_key())
            .collect();
        let in_file = |n: &str| known.iter().chain(&theirs).any(|t| t.lists(n));
        let names: Vec<String> = live
            .into_iter()
            // A plain-text variable is no secret, and importing it would make it one.
            .filter(|(n, l)| !l.plain && !in_file(n))
            .map(|(n, _)| n)
            .collect();
        let all = names.len();
        let names: Vec<String> = names
            .into_iter()
            .filter(|n| valid(&[], Some((&place, n))))
            .collect();
        if names.len() < all {
            let why = format!(
                "{} secret(s) left out: sync.toml cannot hold their names",
                all - names.len()
            );
            self.items.push(target_item(&place, Action::Unknown, why));
        }
        // A Worker is no [[resource]]: a target, maybe without secrets, says whose it is.
        let whose = matches!(place, Place::Worker { .. }) && known.is_none() && theirs.is_empty();
        if !names.is_empty() || whose {
            self.targets.push((place, names));
        }
    }

    /// The entries of a list, or `None` after saying why there is none.
    fn list(
        &mut self,
        area: &str,
        what: &str,
        got: Result<Fetched, HttpError>,
    ) -> Option<Vec<Value>> {
        let why = match got {
            Ok(Fetched::Ok(Value::Array(list))) => return Some(list),
            Ok(Fetched::Ok(_)) => "unexpected answer".to_string(),
            Ok(Fetched::NotFound) => "not found (404), or the token cannot see it".to_string(),
            Ok(Fetched::Forbidden(why)) => why,
            Err(e) => e.to_string(),
        };
        self.unread(area, what, format!("cannot be read: {why}"));
        None
    }

    /// A repo and its environments. `path` is the sync file.
    pub fn github(&mut self, repo: &(String, String), path: &Path, clients: &Clients) {
        let Some(http) = self.client(Service::Github, "github", clients) else {
            return;
        };
        let place = |environment| Place::Github {
            owner: repo.0.clone(),
            name: repo.1.clone(),
            environment,
            allow_unknown_plan: false,
        };
        let whole = SyncFile {
            targets: vec![super::Target {
                place: place(None),
                secrets: Vec::new(),
                managed: Vec::new(),
            }],
            ..self.file.clone()
        };
        // Repository secrets that hoist.toml does not allow are not for this file.
        if self.whole || refuse_repo_secrets(&whole, path, FILE).is_ok() {
            self.place(&http, place(None));
        }
        let at = format!("/repos/{}/{}/environments", seg(&repo.0), seg(&repo.1));
        // Said already: the repo cannot be read at all.
        let label = place(None).label();
        let failed = |i: &Item| i.kind == "sync-target" && i.key == label;
        if self.whole && self.items.iter().any(failed) {
            return;
        }
        let what = format!("{label} environments");
        let got = http.get_all(&at, Some("environments"));
        let list = self.list("github", &what, got);
        for e in list.iter().flatten().filter_map(|e| e["name"].as_str()) {
            let own = place(Some(e.to_string()));
            match valid(&[], Some((&own, "A"))) {
                true => self.place(&http, own),
                false => self.unread(
                    "github",
                    &what,
                    "an environment is left out: sync.toml cannot hold its name",
                ),
            }
        }
    }

    pub fn cloudflare(&mut self, accounts: &BTreeSet<String>, clients: &Clients) {
        const KINDS: [&str; 7] = [
            "cloudflare-r2",
            "cloudflare-kv",
            "cloudflare-d1",
            "cloudflare-queue",
            "cloudflare-pages-project",
            "cloudflare-pages",
            "cloudflare-worker",
        ];
        if !self.looks_at("cloudflare", &KINDS) {
            return;
        }
        let Some(http) = self.client(Service::Cloudflare, "cloudflare", clients) else {
            return;
        };
        if accounts.is_empty() {
            self.unread(
                "cloudflare",
                "account",
                "add `account` under `[cloudflare]`, or set CLOUDFLARE_ACCOUNT_ID, to the account to \
                 look in",
            );
        }
        for a in accounts {
            let base = format!("/accounts/{}", seg(a));
            if self.looks_at("cloudflare", &["cloudflare-r2"]) {
                let got = buckets(&http, &base);
                let list = self.list("cloudflare", "r2_bucket", got);
                for name in list.iter().flatten().filter_map(|b| b["name"].as_str()) {
                    let kind = Kind::R2 {
                        settings: Box::new(infra::plain_bucket(name)),
                        credentials: None,
                    };
                    self.resource(kind, a, name);
                }
            }
            for (path, field, kind, id) in [
                ("storage/kv/namespaces", "title", Kind::Kv, KINDS[1]),
                ("d1/database", "name", Kind::D1, KINDS[2]),
                ("queues", "queue_name", Kind::Queue, KINDS[3]),
            ] {
                if !self.looks_at("cloudflare", &[id]) {
                    continue;
                }
                let got = http.get_all(&format!("{base}/{path}"), None);
                let list = self.list("cloudflare", path, got);
                for name in list.iter().flatten().filter_map(|v| v[field].as_str()) {
                    self.resource(kind.clone(), a, name);
                }
            }
            if self.looks_at("cloudflare", &[KINDS[4], KINDS[5]]) {
                let got = http.get_all(&format!("{base}/pages/projects"), None);
                let list = self.list("cloudflare", "pages_project", got);
                for v in list.iter().flatten() {
                    let Some(name) = v["name"].as_str() else {
                        continue;
                    };
                    let branch = v["production_branch"].as_str().map(str::to_string);
                    if !self.matches(name) {
                        continue;
                    }
                    self.resource(Kind::Pages { branch }, a, name);
                    if self.whole {
                        let hosts = v["domains"].as_array().into_iter().flatten();
                        let hosts = hosts.filter_map(Value::as_str);
                        let own = hosts.filter(|h| !h.ends_with(".pages.dev"));
                        let id = format!("{}/{name}@{a}", KINDS[4]);
                        self.domains.insert(id, own.map(str::to_string).collect());
                    }
                    for environment in ["production", "preview"] {
                        let place = Place::Pages {
                            account: a.clone(),
                            project: name.into(),
                            environment: environment.into(),
                        };
                        // The list mostly has it all: no request per project then.
                        self.place_as(place, |place, _| {
                            match v["deployment_configs"][environment].is_object() {
                                true => Found::Listed(remote::pages_listing(v, environment)),
                                false => remote::read(&http, place),
                            }
                        });
                    }
                }
            }
            if self.looks_at("cloudflare", &[KINDS[6]]) {
                let got = http.get_all(&format!("{base}/workers/scripts"), None);
                let list = self.list("cloudflare", "worker", got);
                for name in list.iter().flatten().filter_map(|v| v["id"].as_str()) {
                    if !self.matches(name) {
                        continue;
                    }
                    let place = Place::Worker {
                        account: a.clone(),
                        name: name.into(),
                    };
                    self.place(&http, place);
                }
            }
            if self.whole {
                self.hosts(&http, a, &base);
            }
        }
    }

    /// The domains of the account and the Workers behind them.
    fn hosts(&mut self, http: &Http, account: &str, base: &str) {
        let got = http.get_all(&format!("/zones?account.id={}", seg(account)), None);
        let list = self.list("cloudflare", "zones", got);
        let names = list.iter().flatten().filter_map(|z| z["name"].as_str());
        self.zones.extend(names.map(str::to_string));
        let got = http.get_all(&format!("{base}/workers/domains"), None);
        let list = self.list("cloudflare", "workers/domains", got);
        for v in list.iter().flatten() {
            if let (Some(host), Some(name)) = (v["hostname"].as_str(), v["service"].as_str()) {
                let place = Place::Worker {
                    account: account.into(),
                    name: name.into(),
                };
                self.domains
                    .entry(place.state_key())
                    .or_default()
                    .push(host.into());
            }
        }
    }

    /// `declared`: apps to look for one by one when no list has them; their organization may be one
    /// that nobody named.
    pub fn fly(&mut self, orgs: &BTreeSet<String>, declared: &BTreeSet<String>, clients: &Clients) {
        if !self.looks_at("fly", &["fly", "fly-app"]) {
            return;
        }
        let Some(http) = self.client(Service::Fly, "fly", clients) else {
            return;
        };
        for org in orgs {
            let got = http.get_json(&format!("/apps?org_slug={}", seg(org)));
            let got = got.map(|g| match g {
                Fetched::Ok(v) => Fetched::Ok(match &v["apps"] {
                    Value::Null => Value::Array(Vec::new()),
                    apps => apps.clone(),
                }),
                other => other,
            });
            let list = self.list("fly", org, got);
            for name in list.iter().flatten().filter_map(|v| v["name"].as_str()) {
                if !self.matches(name) {
                    continue;
                }
                let app = http.get_json(&format!("/apps/{}", seg(name)));
                self.app(&http, name, app.ok(), org);
            }
        }
        for name in declared {
            if self
                .resources
                .iter()
                .any(|r| r.id() == format!("fly-app/{name}"))
            {
                continue;
            }
            match http.get_json(&format!("/apps/{}", seg(name))) {
                Ok(Fetched::NotFound) => {}
                Ok(Fetched::Forbidden(why)) => self.unread("fly", &format!("app/{name}"), why),
                Err(e) => self.unread(
                    "fly",
                    &format!("app/{name}"),
                    format!("cannot be read: {e}"),
                ),
                Ok(app) => self.app(&http, name, Some(app), "personal"),
            }
        }
    }

    /// One app as its own read has it. `personal` stands for an organization that may have another
    /// slug, so the app's own answer wins over `org`.
    fn app(&mut self, http: &Http, name: &str, app: Option<Fetched>, org: &str) {
        let slug = match app {
            Some(Fetched::Ok(v)) => v["organization"]["slug"].as_str().map(str::to_string),
            _ => None,
        };
        let org = slug.unwrap_or_else(|| org.to_string());
        self.resource(Kind::FlyApp { org }, "", name);
        let place = Place::Fly {
            app: name.into(),
            deploy: true,
        };
        self.place(http, place);
    }
}

/// R2 pages with a cursor and holds its list one level deeper than the other lists.
fn buckets(http: &Http, base: &str) -> Result<Fetched, HttpError> {
    let mut all = Vec::new();
    let mut cursor = String::new();
    for _ in 0..MAX_PAGES {
        let v = match http.get_json(&format!("{base}/r2/buckets?per_page=1000{cursor}"))? {
            Fetched::Ok(v) => v,
            other => return Ok(other),
        };
        let Some(page) = v["result"]["buckets"].as_array() else {
            return Ok(Fetched::Ok(Value::Null));
        };
        all.extend(page.iter().cloned());
        match v["result_info"]["cursor"].as_str() {
            Some(c) if !c.is_empty() && !page.is_empty() => cursor = format!("&cursor={}", seg(c)),
            _ => return Ok(Fetched::Ok(Value::Array(all))),
        }
    }
    Ok(Fetched::Ok(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::has_word;

    #[test]
    fn a_project_takes_only_names_with_its_name_as_a_word() {
        for (name, has) in [
            ("app", true),
            ("app-db", true),
            ("my_app.eu", true),
            ("whatsapp-db", false),
            ("apps", false),
            ("whatsapp-app", true),
            ("äpp-app2", false),
        ] {
            assert_eq!(has_word(name, "app"), has, "{name}");
        }
    }
}
