//! `hoist sync overview` (spec §19.10): every `projects/*/sync.toml` of a central repo against what
//! the providers report, as one Markdown page: what each project has, and what no project has.
//! GET only, names only.

use super::access::Clients;
use super::config::{Status, Store};
use super::import::{Finder, scopes};
use super::infra::{Kind, Resource};
use super::remote::{Listing, Live};
use super::state::{self, State};
use super::{
    Action, FILE, HoistError, Item, PROJECTS, Path, PathBuf, Place, Report, SyncFile, finish,
    folder, item, load, projects, target_item,
};
use crate::release::edit::today;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

const NAME: &str = "sync overview";
const INVENTORY: &str = "INVENTORY.md";

struct Project {
    name: String,
    path: PathBuf,
    file: SyncFile,
    state: State,
}

impl Project {
    /// Whether the place belongs to it, with or without a secret there. Whoever has one environment
    /// of a repo or Pages project has the others too.
    fn has(&self, place: &Place) -> bool {
        let named = |t: &super::Target| home(&t.place) == home(place);
        let repo = matches!((place, &self.file.repo), (Place::Github { owner, name, .. }, Some(r))
            if owner.eq_ignore_ascii_case(&r.0) && name.eq_ignore_ascii_case(&r.1));
        repo || self.file.targets.iter().any(named)
            || self.file.resources.iter().any(|r| r.brings(place))
    }

    fn lists(&self, key: &str, secret: &str) -> bool {
        let mut at = self.file.targets.iter();
        at.any(|t| t.place.state_key() == key && t.lists(secret))
    }

    fn retired(&self) -> bool {
        self.file.status == Status::Retired
    }
}

/// A place without its environment.
fn home(place: &Place) -> String {
    let mut place = place.clone();
    match &mut place {
        Place::Github { environment, .. } => *environment = None,
        Place::Pages { environment, .. } => environment.clear(),
        _ => {}
    }
    place.state_key()
}

/// What a page about the projects needs.
struct Page<'a> {
    projects: &'a [Project],
    found: &'a Finder<'a>,
    items: Vec<Item>,
    /// Something to do, by project; under `""` what belongs to none.
    todo: BTreeMap<&'a str, Vec<String>>,
}

pub fn run(
    dir: &Path,
    fly_orgs: &[String],
    write: bool,
    verbose: bool,
) -> Result<Report, HoistError> {
    let all = dir.join(PROJECTS);
    let paths = match all.is_dir() {
        true => projects(&all)?,
        false => Vec::new(),
    };
    if paths.is_empty() {
        return Err(HoistError::Usage(format!(
            "no {PROJECTS}/<name>/{FILE} in {}: run it in the repo that holds all projects, or \
             start one with `hoist sync import --file {PROJECTS}/<name>/{FILE} --repo owner/name \
             --write`",
            dir.display()
        )));
    }
    let mut all = Vec::new();
    for (name, path) in paths {
        all.push(Project {
            file: load(&path)?,
            state: State::load(&state::path_for(&path)?)?,
            name,
            path,
        });
    }
    let files: Vec<&SyncFile> = all.iter().map(|p| &p.file).collect();
    let none = SyncFile::default();
    let clients = Clients::new(&files, dir, false, verbose);
    let mut found = Finder::whole(&none);
    for repo in repos(&files) {
        found.github(&repo, &dir.join(FILE), &clients);
    }
    let (accounts, orgs) = scopes(&files, fly_orgs);
    found.cloudflare(&accounts, &clients);
    let mut apps = BTreeSet::new();
    for f in &files {
        apps.extend(f.targets.iter().filter_map(|t| match &t.place {
            Place::Fly { app, .. } => Some(app.clone()),
            _ => None,
        }));
        let own = |r: &&Resource| matches!(r.kind, Kind::FlyApp { .. });
        apps.extend(f.resources.iter().filter(own).map(|r| r.name.clone()));
    }
    found.fly(&orgs, &apps, &clients);

    let mut page = Page {
        projects: &all,
        found: &found,
        items: found.items.clone(),
        todo: BTreeMap::new(),
    };
    page.resources();
    page.places();
    page.shared_keys();
    let text = page.markdown();
    let mut report = finish(NAME, page.items, Vec::new());
    match write {
        true => {
            let path = dir.join(INVENTORY);
            crate::system::write_atomic(&path, &text)
                .map_err(|e| HoistError::Io(format!("{}: {}", path.display(), e.kind())))?;
            report.hint = Some(format!("wrote {}\n", path.display()).into());
        }
        false => report.text = Some(text),
    }
    Ok(report)
}

/// Every repo a project names, once; GitHub's names ignore case.
fn repos(files: &[&SyncFile]) -> Vec<(String, String)> {
    let mut out: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut add = |owner: &String, name: &String| {
        out.entry(format!("{owner}/{name}").to_lowercase())
            .or_insert_with(|| (owner.clone(), name.clone()));
    };
    for f in files {
        if let Some((owner, name)) = &f.repo {
            add(owner, name);
        }
        for t in &f.targets {
            if let Place::Github { owner, name, .. } = &t.place {
                add(owner, name);
            }
        }
    }
    out.into_values().collect()
}

/// A provider's text in a table cell, as code.
fn code(text: &str) -> String {
    let clean = text.chars().map(|c| match c {
        '`' => '\'',
        c if c.is_control() => ' ',
        c => c,
    });
    format!("`{}`", clean.collect::<String>().replace('|', "\\|"))
}

fn names<'a>(all: impl IntoIterator<Item = &'a str>) -> String {
    all.into_iter().map(code).collect::<Vec<_>>().join(", ")
}

fn or_none(cell: String) -> String {
    match cell.is_empty() {
        true => "–".into(),
        false => cell,
    }
}

/// How the page calls a type of resource.
fn word(kind: &Kind) -> &'static str {
    match kind {
        Kind::R2 { .. } => "R2 bucket",
        Kind::Kv => "KV namespace",
        Kind::D1 => "D1 database",
        Kind::Queue => "Queue",
        Kind::Pages { .. } => "Pages project",
        Kind::FlyApp { .. } => "Fly app",
    }
}

/// Where a store's values are: two projects with the same text read the same values.
fn store_id(store: &Store, sync: &Path) -> String {
    match store {
        Store::Ee { file } => format!("ee {file}"),
        Store::Dotenv { file } | Store::Sops { file } if file.starts_with("~/") => file.clone(),
        Store::Dotenv { file } | Store::Sops { file } => {
            let path = folder(sync).join(file);
            let path = std::fs::canonicalize(&path).unwrap_or(path);
            path.display().to_string()
        }
        Store::Env {} => "the environment".into(),
        Store::Command { command, .. } => command.join(" "),
    }
}

/// The names a target lists, and whether each may be missing.
fn listed(t: &super::Target) -> impl Iterator<Item = (&String, bool)> {
    let own = t.secrets.iter().map(|s| (&s.name, s.optional));
    own.chain(t.managed.iter().map(|m| (&m.name, false)))
}

/// Secrets the page is about: no plain variable.
fn secrets(live: &Listing) -> impl Iterator<Item = (&String, &Live)> {
    live.iter().filter(|(_, l)| !l.plain)
}

impl<'a> Page<'a> {
    /// One finding; `whose` gets it as something to do when it is one.
    fn say(&mut self, whose: &[&'a Project], what: Item, todo: Option<String>) {
        if let Some(todo) = todo {
            for p in whose {
                self.todo.entry(&p.name).or_default().push(todo.clone());
            }
            if whose.is_empty() {
                self.todo.entry("").or_default().push(todo);
            }
        }
        self.items.push(what);
    }

    /// Whether the provider's list `what` of `area` could not be read.
    fn unread(&self, area: &str, what: &[&str]) -> bool {
        let of = |i: &Item| i.kind == "sync-import" && i.area == area;
        let mut all = self.found.items.iter().filter(|i| of(i));
        all.any(|i| {
            i.key == area
                || i.key == "account"
                || what.iter().any(|w| i.key.eq_ignore_ascii_case(w))
        })
    }

    /// The same for an app that was not found. A token that may not list an organization may get a
    /// 404 for its apps, so such an app is missing only when its organization could be listed: the one
    /// a file names, else every one hoist looked in.
    fn unread_app(&self, app: &str) -> bool {
        let all = self.projects.iter().flat_map(|p| &p.file.resources);
        let orgs: Vec<&str> = all
            .filter(|r| r.name == app)
            .filter_map(|r| match &r.kind {
                Kind::FlyApp { org } => Some(org.as_str()),
                _ => None,
            })
            .collect();
        let own = format!("app/{app}");
        match orgs.is_empty() {
            true => {
                let one = |i: &Item| i.kind != "sync-import" || i.key.starts_with("app/");
                let mut fly = self.found.items.iter().filter(|i| i.area == "fly");
                self.unread("fly", &[&own]) || fly.any(|i| !one(i))
            }
            false => self.unread("fly", &[&[own.as_str()], &orgs[..]].concat()),
        }
    }

    /// The verdict on something that exists, from the projects that declare it.
    fn exists(&self, owners: &[&Project]) -> (Action, String) {
        let all: Vec<&str> = owners.iter().map(|p| p.name.as_str()).collect();
        match owners {
            [] => (
                Action::Drift,
                "no project has it; add it to one, or delete it if nothing uses it".into(),
            ),
            [p] if p.retired() => (
                Action::Drift,
                format!("project {} is retired, but this still exists", p.name),
            ),
            [p] => (Action::Ok, format!("project {}", p.name)),
            _ => (
                Action::Drift,
                format!("more than one project declares it: {}", all.join(", ")),
            ),
        }
    }

    fn judge(
        &mut self,
        owners: &[&'a Project],
        label: &str,
        item: impl Fn(Action, String) -> Item,
    ) {
        let (action, why) = self.exists(owners);
        let todo = (action == Action::Drift && !owners.is_empty()).then(|| match owners {
            [_] => format!("retired, but {label} still exists"),
            _ => format!("{label} is declared by more than one project"),
        });
        self.say(owners, item(action, why), todo);
    }

    fn resources(&mut self) {
        let (all, found) = (self.projects, self.found);
        let mut declared = BTreeMap::new();
        for p in all {
            for r in &p.file.resources {
                let id = r.unique();
                declared
                    .entry(id)
                    .or_insert_with(|| (r, Vec::new()))
                    .1
                    .push(p);
            }
        }
        for r in &found.resources {
            declared.remove(&r.unique());
            let owners = self.holders(r);
            let label = format!("{} {}", word(&r.kind), code(&r.name));
            self.judge(&owners, &label, |action, why| r.item(action, why));
        }
        for (r, owners) in declared.into_values() {
            let unread = match &r.kind {
                Kind::R2 { .. } => self.unread("cloudflare", &["r2_bucket"]),
                Kind::Kv => self.unread("cloudflare", &["storage/kv/namespaces"]),
                Kind::D1 => self.unread("cloudflare", &["d1/database"]),
                Kind::Queue => self.unread("cloudflare", &["queues"]),
                Kind::Pages { .. } => self.unread("cloudflare", &["pages_project"]),
                Kind::FlyApp { .. } => self.unread_app(&r.name),
            };
            if unread {
                self.say(&[], r.item(Action::Unknown, "could not be read"), None);
                continue;
            }
            // A retired project may still list what is already gone.
            if owners.iter().all(|p| p.retired()) {
                self.say(
                    &[],
                    r.item(Action::Ok, "gone, as its project is retired"),
                    None,
                );
                continue;
            }
            let todo = format!("{} {} does not exist", word(&r.kind), code(&r.name));
            let why = "declared, but it does not exist; `hoist sync apply` creates it";
            self.say(&owners, r.item(Action::Drift, why), Some(todo));
        }
    }

    /// The projects of a place, its own first: a file without `repo` holds shared keys.
    fn owners(&self, place: &Place) -> Vec<&'a Project> {
        let mut all: Vec<&Project> = self.projects.iter().filter(|p| p.has(place)).collect();
        all.sort_by_key(|p| p.file.repo.is_none());
        all
    }

    /// The projects that declare a resource, else the one that has a secret there.
    fn holders(&self, r: &Resource) -> Vec<&'a Project> {
        let id = r.unique();
        let declares = |p: &&Project| p.file.resources.iter().any(|o| o.unique() == id);
        let all: Vec<&Project> = self.projects.iter().filter(declares).collect();
        if !all.is_empty() {
            return all;
        }
        let mut places = self.projects.iter().flat_map(|p| &p.file.targets);
        let place = places.find(|t| r.brings(&t.place));
        let one = place.and_then(|t| self.owners(&t.place).first().copied());
        one.into_iter().collect()
    }

    fn places(&mut self) {
        let (all, found) = (self.projects, self.found);
        let mut seen = BTreeSet::new();
        for (place, live) in &found.live {
            let key = place.state_key();
            seen.insert(key.clone());
            let owners = self.owners(place);
            if let Place::Worker { name, .. } = place {
                // Several projects may put a secret into one Worker, such as a shared key.
                let one = &owners[..owners.len().min(1)];
                let worker = |action, why| Item {
                    kind: "worker".into(),
                    ..target_item(place, action, why)
                };
                self.judge(one, &format!("Worker {}", code(name)), worker);
            }
            for (name, _) in secrets(live) {
                let by: Vec<&Project> = all.iter().filter(|p| p.lists(&key, name)).collect();
                let label = format!("secret {} at {}", code(name), code(&place.id()));
                if !by.is_empty() {
                    self.judge(&by, &label, |action, why| item(place, name, action, why));
                } else if !owners.is_empty() {
                    let why = format!("exists, but no {FILE} lists it");
                    let what = item(place, name, Action::Drift, why);
                    self.say(&owners[..1], what, Some(format!("{label} is in no {FILE}")));
                }
                // A place without a project: its own item says so.
            }
            for p in all.iter().filter(|p| !p.retired()) {
                let targets = p.file.targets.iter().filter(|t| t.place.state_key() == key);
                for (name, optional) in targets.flat_map(listed) {
                    if live.get(name).is_none_or(|l| l.plain) {
                        if optional {
                            let why = "optional, and not set";
                            self.say(&[p], item(place, name, Action::Ok, why), None);
                            continue;
                        }
                        let why = format!("project {} lists it, but it is not there", p.name);
                        let todo =
                            format!("secret {} at {} is missing", code(name), code(&place.id()));
                        self.say(&[p], item(place, name, Action::Drift, why), Some(todo));
                    }
                }
            }
        }
        for p in all.iter().filter(|p| !p.retired()) {
            for t in p
                .file
                .targets
                .iter()
                .filter(|t| !seen.contains(&t.place.state_key()))
            {
                self.absent(p, &t.place);
            }
        }
    }

    /// A target that no list of its provider has.
    fn absent(&mut self, p: &'a Project, place: &Place) {
        let label = place.label();
        // The read of the place itself, or of its repo, already said why.
        let repo = label.split(':').next().unwrap_or_default();
        let failed = |i: &Item| {
            let same = |k: &str| i.key.eq_ignore_ascii_case(k);
            i.kind == "sync-target" && (same(&label) || same(repo))
        };
        let (area, _) = place.item_kind();
        let unread = self.found.items.iter().any(|i| i.area == area && failed(i))
            || match place {
                Place::Github { .. } => self.unread(area, &[&format!("{repo} environments")]),
                Place::Worker { .. } => self.unread(area, &["worker"]),
                Place::Pages { .. } => self.unread(area, &["pages_project"]),
                Place::Fly { app, .. } => self.unread_app(app),
            };
        let what = match unread {
            true => (Action::Unknown, "could not be read"),
            false => (Action::Drift, "declared, but it does not exist"),
        };
        let todo = (!unread).then(|| format!("{} does not exist", code(&place.id())));
        self.say(&[p], target_item(place, what.0, what.1), todo);
    }

    /// `rotate` reaches the places of one file only, so a value two files send falls apart.
    fn shared_keys(&mut self) {
        let mut users: BTreeMap<(String, &str), BTreeMap<&str, &'a Project>> = BTreeMap::new();
        for p in self.projects {
            for s in p.file.targets.iter().flat_map(|t| &t.secrets) {
                let store = store_id(&p.file.stores[&s.store], &p.path);
                let id = (store, s.key.as_str());
                users.entry(id).or_default().insert(&p.name, p);
            }
        }
        for ((store, key), by) in users.into_iter().filter(|(_, by)| by.len() > 1) {
            let all: Vec<&str> = by.keys().copied().collect();
            let what = Item {
                area: "sync".into(),
                kind: "shared-key".into(),
                key: key.to_string(),
                action: Action::Drift,
                reason: format!(
                    "{} send the same value ({store}); `hoist sync rotate` in one leaves the others \
                     behind: list all its places in one file, such as {PROJECTS}/shared/{FILE}, or \
                     give each project its own value",
                    all.join(" and ")
                ),
                source: FILE.into(),
                verify: None,
            };
            let todo = format!("key {} is also in the file of another project", code(key));
            self.say(&by.into_values().collect::<Vec<_>>(), what, Some(todo));
        }
    }

    fn markdown(&self) -> String {
        let mut out = format!(
            "# Infra and secrets\n\nMade by `hoist sync overview --write` on {}; do not edit. Names \
             only, never a value.\n",
            today()
        );
        let unread: Vec<&Item> = self.found.items.iter().collect();
        if !unread.is_empty() {
            out.push_str("\n**Not complete.** hoist could not read:\n\n");
            for i in unread {
                let _ = writeln!(out, "- {} {}: {}", i.area, code(&i.key), code(&i.reason));
            }
        }
        self.projects_table(&mut out);
        self.todo_list(&mut out);
        self.nobody(&mut out);
        self.secrets_table(&mut out);
        self.domains(&mut out);
        out
    }

    fn projects_table(&self, out: &mut String) {
        out.push_str(
            "\n## Projects\n\n| Project | Status | Repo | Infra | Domains | Secrets | To do |\n| \
             --- | --- | --- | --- | --- | --- | --- |\n",
        );
        for p in self.projects {
            let mut infra: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            let mut hosts: BTreeSet<&str> = BTreeSet::new();
            let mut serve = |id: &str| {
                hosts.extend(
                    self.found
                        .domains
                        .get(id)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                );
            };
            for r in &p.file.resources {
                infra.entry(word(&r.kind)).or_default().insert(&r.name);
                serve(&r.unique());
            }
            let mut count = BTreeSet::new();
            for t in &p.file.targets {
                count.extend(t.secrets.iter().map(|s| (s.store.clone(), &s.key)));
                // No store has it, so each place counts.
                let at = t.place.state_key();
                count.extend(t.managed.iter().map(|m| (at.clone(), &m.name)));
                let owner = self
                    .owners(&t.place)
                    .first()
                    .is_some_and(|o| o.name == p.name);
                let (what, name, id) = match &t.place {
                    _ if !owner => continue,
                    Place::Github { .. } => continue,
                    Place::Worker { name, .. } => ("Worker", name, t.place.state_key()),
                    Place::Pages {
                        account, project, ..
                    } => {
                        let id = format!("cloudflare-pages-project/{project}@{account}");
                        ("Pages project", project, id)
                    }
                    Place::Fly { app, .. } => ("Fly app", app, String::new()),
                };
                infra.entry(what).or_default().insert(name);
                serve(&id);
            }
            let infra: Vec<String> = infra
                .into_iter()
                .map(|(what, all)| format!("{what}: {}", names(all)))
                .collect();
            let repo = p.file.repo.as_ref().map(|(o, n)| code(&format!("{o}/{n}")));
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} |",
                code(&p.name),
                p.file.status.as_str(),
                or_none(repo.unwrap_or_default()),
                or_none(infra.join("; ")),
                or_none(names(hosts)),
                count.len(),
                self.todo.get(p.name.as_str()).map_or(0, Vec::len),
            );
        }
    }

    fn todo_list(&self, out: &mut String) {
        let all: Vec<_> = self.todo.iter().filter(|(p, _)| !p.is_empty()).collect();
        if all.is_empty() {
            return;
        }
        out.push_str("\n## To do\n\n");
        for (project, todo) in all {
            for t in todo {
                let _ = writeln!(out, "- {}: {t}", code(project));
            }
        }
    }

    /// What exists and is in no file.
    fn nobody(&self, out: &mut String) {
        let mut rows: Vec<(&str, &str, String, String)> = Vec::new();
        let hosts = |id: &str| {
            let all = self.found.domains.get(id).into_iter().flatten();
            names(all.map(String::as_str))
        };
        let at = |of: &dyn Fn(&Place) -> bool| {
            let here = self.found.live.iter().filter(|(p, _)| of(p));
            let all: BTreeSet<&str> = here
                .flat_map(|(_, l)| secrets(l).map(|(n, _)| n.as_str()))
                .collect();
            names(all)
        };
        for r in &self.found.resources {
            let id = r.unique();
            if self.holders(r).is_empty() {
                rows.push((word(&r.kind), &r.name, hosts(&id), at(&|p| r.brings(p))));
            }
        }
        for (place, _) in &self.found.live {
            if let Place::Worker { name, .. } = place
                && self.owners(place).is_empty()
            {
                let key = place.state_key();
                rows.push(("Worker", name, hosts(&key), at(&|p| p.state_key() == key)));
            }
        }
        if rows.is_empty() {
            return;
        }
        rows.sort();
        let _ = write!(
            out,
            "\n## In no project ({})\n\nAdd each to a project, or delete it if nothing uses it.\n\n| \
             Type | Name | Domains | Secrets |\n| --- | --- | --- | --- |\n",
            rows.len()
        );
        for (what, name, hosts, secrets) in rows {
            let (hosts, secrets) = (or_none(hosts), or_none(secrets));
            let _ = writeln!(out, "| {what} | {} | {hosts} | {secrets} |", code(name));
        }
    }

    /// When the secret was last set: GitHub says it, else this computer's own record.
    fn set(&self, p: &Project, place: &Place, name: &str) -> Option<String> {
        let key = place.state_key();
        let mut live = self.found.live.iter().filter(|(l, _)| l.state_key() == key);
        let github = matches!(place, Place::Github { .. });
        let theirs = live.find_map(|(_, l)| l.get(name)?.marker.clone().filter(|_| github));
        let own = || Some(p.state.targets.get(&key)?.secrets.get(name)?.at.clone());
        theirs.or_else(own)?.get(..10).map(str::to_string)
    }

    fn secrets_table(&self, out: &mut String) {
        // By name first: the same name in two projects is mostly the same provider.
        let mut rows: BTreeMap<(&str, &str, &str), Vec<String>> = BTreeMap::new();
        for p in self.projects {
            for t in &p.file.targets {
                // A shared key: the project it reaches.
                let whose = match self.owners(&t.place).first() {
                    Some(o) if o.name != p.name => format!(" (project {})", code(&o.name)),
                    _ => String::new(),
                };
                let at = code(&t.place.id());
                let when = |name: &str| {
                    let when = self.set(p, &t.place, name);
                    when.map_or_else(String::new, |d| format!(", set {d}"))
                };
                for s in &t.secrets {
                    let id = (s.name.as_str(), p.name.as_str(), s.key.as_str());
                    let place = format!("{at}{whose}{}", when(&s.name));
                    rows.entry(id).or_default().push(place);
                }
                for m in &t.managed {
                    let id = (m.name.as_str(), p.name.as_str(), "");
                    let place = format!("{at}{whose}{}, by {}", when(&m.name), code(&m.by));
                    rows.entry(id).or_default().push(place);
                }
            }
        }
        if rows.is_empty() {
            return;
        }
        out.push_str(
            "\n## Secrets\n\n`set`: when it was last written, where that is known.\n\n| Secret | \
             Project | Where |\n| --- | --- | --- |\n",
        );
        for ((name, project, _), places) in rows {
            let places = places.join("; ");
            let _ = writeln!(out, "| {} | {} | {places} |", code(name), code(project));
        }
    }

    fn domains(&self, out: &mut String) {
        if self.found.zones.is_empty() {
            return;
        }
        let mut users: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for (id, hosts) in &self.found.domains {
            let r = self.found.resources.iter().find(|r| r.unique() == *id);
            let owners = match r {
                Some(r) => self.holders(r),
                None => {
                    // From the files: the Worker's secrets may not have been readable.
                    let mut all = self.projects.iter().flat_map(|p| &p.file.targets);
                    let own = all.find(|t| t.place.state_key() == *id);
                    own.map_or(Vec::new(), |t| self.owners(&t.place))
                }
            };
            let whose = match owners.first() {
                Some(p) => code(&p.name),
                None => format!("{} (no project)", code(id.split('@').next().unwrap_or(id))),
            };
            for host in hosts {
                // The longest zone wins: `a.example.com` may be a zone of its own.
                let of = |z: &&String| {
                    host.strip_suffix(z.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
                };
                let zone = self.found.zones.iter().filter(of).max_by_key(|z| z.len());
                if let Some(zone) = zone {
                    users.entry(zone).or_default().insert(whose.clone());
                }
            }
        }
        out.push_str(
            "\n## Domains\n\nWho serves a host of the domain with Pages or a Worker. hoist does not \
             look at other DNS records.\n\n| Domain | Used by |\n| --- | --- |\n",
        );
        for zone in &self.found.zones {
            let by = users.get(zone.as_str()).into_iter().flatten().cloned();
            let by = or_none(by.collect::<Vec<_>>().join(", "));
            let _ = writeln!(out, "| {} | {by} |", code(zone));
        }
    }
}
