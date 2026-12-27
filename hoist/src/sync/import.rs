//! `hoist sync import` (spec §19.9): what already exists at the providers, as entries for
//! `sync.toml`. GET only; it reads names, never a value (no provider shows one).

use super::config::{Defaults, SyncFile};
use super::infra::{self, Kind, Resource};
use super::remote::{self, Found};
use super::{
    Action, FILE, HoistError, Item, OWN_CREDENTIALS, Path, Place, Report, Service, SyncArgs,
    finish, folder, load, parse, refuse_repo_secrets, store, target_item,
};
use crate::http::{Fetched, Http, HttpError, seg};
use serde_json::Value;
use std::collections::BTreeSet;
use toml_edit::{ArrayOfTables, DocumentMut, Item as Toml, Table, value};

const NAME: &str = "sync import";
/// More pages of buckets than this is a server that does not page.
const MAX_PAGES: usize = 1000;

struct Finder<'a> {
    file: &'a SyncFile,
    args: &'a SyncArgs,
    /// `CLOUDFLARE_ACCOUNT_ID`: an entry of this account names none.
    account: Option<String>,
    resources: Vec<Resource>,
    /// Places with the secret names `file` does not have for them.
    targets: Vec<(Place, Vec<String>)>,
    items: Vec<Item>,
}

pub fn run(
    dir: &Path,
    args: &SyncArgs,
    fly_orgs: &[String],
    write: bool,
    verbose: bool,
) -> Result<Report, HoistError> {
    let path = dir.join(args.file.as_deref().unwrap_or(Path::new(FILE)));
    let new = !path.exists();
    let file = match new {
        true => SyncFile {
            store: Some("main".into()),
            stores: Default::default(),
            resources: Vec::new(),
            targets: Vec::new(),
        },
        false => load(&path)?,
    };
    let mut f = Finder {
        file: &file,
        args,
        account: std::env::var("CLOUDFLARE_ACCOUNT_ID")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        resources: Vec::new(),
        targets: Vec::new(),
        items: Vec::new(),
    };
    f.github(&path, verbose);
    f.cloudflare(verbose);
    f.fly(fly_orgs, verbose);
    let Finder {
        resources,
        targets,
        mut items,
        account,
        ..
    } = f;

    let nothing = resources.is_empty() && targets.is_empty();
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
    let mut hint = None;
    if !nothing {
        let old = match new {
            true => start(&path),
            false => std::fs::read_to_string(&path)
                .map_err(|e| HoistError::Io(format!("{}: {}", path.display(), e.kind())))?,
        };
        let keyed = own_keys(&file, &targets);
        let (full, added) = add(&old, &file, &resources, &keyed, account.as_deref())?;
        // What `plan` would refuse is never written.
        let parsed = parse(&full, &path)?;
        if write {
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
    report.hint = hint;
    Ok(report)
}

/// A first sync.toml.
fn start(path: &Path) -> String {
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
    format!(
        "# What hoist keeps in sync: `hoist sync plan`, `hoist sync apply`. Names only, never a \
         value.\nversion = 1\nstore = \"main\"\n\n# ~/.config/envvars/{name}, a file of `ee`. \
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

fn entry(name: &str, key: &str) -> toml_edit::Value {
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
        let new: Vec<_> = names.iter().map(|(n, k)| entry(n, k)).collect();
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
    let names: toml_edit::Array = names.iter().map(|(n, k)| entry(n, k)).collect();
    t["secrets"] = value(names);
    t
}

/// Whether sync.toml would take these entries.
fn valid(resources: &[Resource], secret: Option<(&Place, &str)>) -> bool {
    const BASE: &str = "version = 1\nstore = \"s\"\n[stores.s]\ntype = \"dotenv\"\nfile = \"f\"\n";
    let none = SyncFile {
        store: None,
        stores: Default::default(),
        resources: Vec::new(),
        targets: Vec::new(),
    };
    let nothing = || Err(HoistError::Usage(String::new()));
    let defaults = Defaults {
        repo: &nothing,
        account: None,
        wrangler: &|_| Err(HoistError::Usage(String::new())),
    };
    let targets: Vec<Keyed> = secret
        .iter()
        .map(|(p, n)| ((*p).clone(), vec![(n.to_string(), n.to_string())]))
        .collect();
    add(BASE, &none, resources, &targets, None)
        .is_ok_and(|(text, _)| SyncFile::parse(&text, FILE, &defaults).is_ok())
}

impl Finder<'_> {
    /// Whether `--target` may pick something of this type.
    fn looks_at(&self, provider: &str, kinds: &[&str]) -> bool {
        let of = |w: &String| {
            w == provider || kinds.contains(&w.split_once('/').map_or(w.as_str(), |(k, _)| k))
        };
        self.args.target.is_empty() || self.args.target.iter().any(of)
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

    fn client(&mut self, service: Service, area: &str, verbose: bool) -> Option<Http> {
        remote::service_client(service, verbose)
            .map_err(|e| self.unread(area, area, e.to_string()))
            .ok()
    }

    fn resource(&mut self, kind: Kind, account: &str, name: &str) {
        let r = Resource {
            kind,
            account: account.into(),
            name: name.into(),
            location: None,
        };
        let args = &self.args.target;
        if !(args.is_empty() || args.iter().any(|w| r.picked_by(w)))
            || self.file.resources.iter().any(|o| o.unique() == r.unique())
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
        let args = &self.args.target;
        if !(args.is_empty() || args.iter().any(|w| place.picked_by(w))) {
            return;
        }
        let known = self
            .file
            .targets
            .iter()
            .find(|t| t.place.state_key() == place.state_key());
        // The file's own entry has options a new one lacks.
        let place = known.map_or(place, |t| t.place.clone());
        let live = match remote::read(http, &place) {
            Found::Listed(live) => live,
            Found::Absent(why) | Found::Blocked(why) | Found::Unknown(why) => {
                self.items.push(target_item(&place, Action::Unknown, why));
                return;
            }
        };
        let in_file = |n: &str| known.is_some_and(|t| t.secrets.iter().any(|s| s.name == n));
        let names: Vec<String> = live
            .into_iter()
            // A plain-text variable is no secret, and importing it would make it one.
            .filter(|(n, l)| !l.plain && !in_file(n))
            .map(|(n, _)| n)
            // `hoist apply` puts its own deploy credentials there.
            .filter(|n| {
                !matches!(place, Place::Github { .. }) || !OWN_CREDENTIALS.contains(&n.as_str())
            })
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
        if !names.is_empty() {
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

    /// The repo behind `origin` and its environments.
    fn github(&mut self, path: &Path, verbose: bool) {
        if !self.looks_at("github", &["github"]) {
            return;
        }
        let Ok((repo, _)) = crate::repo::git::read_repo_local(&folder(path)) else {
            return;
        };
        let Some(http) = self.client(Service::Github, "github", verbose) else {
            return;
        };
        let place = |environment| Place::Github {
            owner: repo.owner.clone(),
            name: repo.name.clone(),
            environment,
            allow_unknown_plan: false,
        };
        let whole = SyncFile {
            targets: vec![super::Target {
                place: place(None),
                secrets: Vec::new(),
            }],
            ..self.file.clone()
        };
        // Repository secrets that hoist.toml does not allow are not for this file.
        if refuse_repo_secrets(&whole, path, FILE).is_ok() {
            self.place(&http, place(None));
        }
        let at = format!(
            "/repos/{}/{}/environments",
            seg(&repo.owner),
            seg(&repo.name)
        );
        let got = http.get_all(&at, Some("environments"));
        let list = self.list("github", "environments", got);
        for e in list.iter().flatten().filter_map(|e| e["name"].as_str()) {
            let own = place(Some(e.to_string()));
            match valid(&[], Some((&own, "A"))) {
                true => self.place(&http, own),
                false => self.unread(
                    "github",
                    "environments",
                    "an environment is left out: sync.toml cannot hold its name",
                ),
            }
        }
    }

    fn cloudflare(&mut self, verbose: bool) {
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
        let mut accounts: BTreeSet<String> = self.account.iter().cloned().collect();
        accounts.extend(self.file.resources.iter().map(|r| r.account.clone()));
        accounts.extend(self.file.targets.iter().filter_map(|t| match &t.place {
            Place::Worker { account, .. } | Place::Pages { account, .. } => Some(account.clone()),
            _ => None,
        }));
        accounts.remove("");
        let Some(http) = self.client(Service::Cloudflare, "cloudflare", verbose) else {
            return;
        };
        if accounts.is_empty() {
            self.unread(
                "cloudflare",
                "account",
                "set CLOUDFLARE_ACCOUNT_ID to the account to look in",
            );
        }
        for a in &accounts {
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
                    self.resource(Kind::Pages { branch }, a, name);
                    for environment in ["production", "preview"] {
                        let place = Place::Pages {
                            account: a.clone(),
                            project: name.into(),
                            environment: environment.into(),
                        };
                        self.place(&http, place);
                    }
                }
            }
            if self.looks_at("cloudflare", &[KINDS[6]]) {
                let got = http.get_all(&format!("{base}/workers/scripts"), None);
                let list = self.list("cloudflare", "worker", got);
                for name in list.iter().flatten().filter_map(|v| v["id"].as_str()) {
                    let place = Place::Worker {
                        account: a.clone(),
                        name: name.into(),
                    };
                    self.place(&http, place);
                }
            }
        }
    }

    fn fly(&mut self, orgs: &[String], verbose: bool) {
        if !self.looks_at("fly", &["fly", "fly-app"]) {
            return;
        }
        let mut orgs: BTreeSet<String> = orgs.iter().cloned().collect();
        if orgs.is_empty() {
            orgs = self
                .file
                .resources
                .iter()
                .filter_map(|r| match &r.kind {
                    Kind::FlyApp { org } => Some(org.clone()),
                    _ => None,
                })
                .collect();
        }
        if orgs.is_empty() {
            orgs.insert("personal".into());
        }
        let Some(http) = self.client(Service::Fly, "fly", verbose) else {
            return;
        };
        for org in &orgs {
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
                // `personal` stands for an organization that may have another slug.
                let slug = match http.get_json(&format!("/apps/{}", seg(name))) {
                    Ok(Fetched::Ok(v)) => v["organization"]["slug"].as_str().map(str::to_string),
                    _ => None,
                };
                let org = slug.unwrap_or_else(|| org.clone());
                self.resource(Kind::FlyApp { org }, "", name);
                let place = Place::Fly {
                    app: name.into(),
                    deploy: true,
                };
                self.place(&http, place);
            }
        }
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
