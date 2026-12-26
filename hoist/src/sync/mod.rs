//! `hoist sync plan|check|apply` (spec §19): `sync.toml` says which secrets belong where and which
//! store holds their values; hoist shows the difference and writes it. No provider gives a secret
//! back, so a state file with keyed hashes says what this computer pushed last.

pub mod config;
pub mod envfile;
pub mod remote;
pub mod state;
pub mod store;

use crate::auth::Secret;
use crate::cli::{SyncArgs, SyncCommand};
use crate::config::SecretScope;
use crate::error::HoistError;
use crate::http::Http;
use crate::ops::check::exit_code;
use crate::org::{confirm, mark_declined};
use crate::report::{Action, HumanStep, Item, Report};
use crate::timeutil::{format_rfc3339, now_secs};
use config::{Defaults, FILE, Place, SecretRef, SyncFile, Target};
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

/// Values by store and key; a missing key is absent.
type Values = HashMap<(String, String), Secret>;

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

#[derive(Default)]
struct Plan<'a> {
    items: Vec<Item>,
    changes: Vec<Change<'a>>,
    /// Scopes whose Fly machines may still run old values.
    deploys: BTreeSet<usize>,
    /// Something `apply` cannot do: it then writes nothing at all.
    blocked: bool,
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
    };
    let agent = agent_session();
    if let (true, SyncCommand::Apply { .. }) = (agent, command) {
        return Ok(owner_only(name));
    }
    let path = dir.join(args.file.as_deref().unwrap_or(Path::new(FILE)));
    let file = load(&path)?;
    let targets = picked(&file, args)?;
    let state_path = state::path_for(&path)?;
    let mut state = State::load(&state_path)?;
    // An agent never makes hoist read a value: its plan compares names only (D-010).
    let values = match agent {
        true => None,
        false => Some(read_values(&file, &targets, &folder(&path))?),
    };
    let mut scopes = Vec::new();
    for target in targets {
        // `apply` needs the token; without one a plan says `unknown`.
        let http = remote::client(&target.place, verbose);
        let (http, found) = match (http, command) {
            (Err(e), SyncCommand::Apply { .. }) => return Err(e),
            (Err(e), _) => (None, Found::Unknown(e.to_string())),
            (Ok(http), _) => {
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
    let mut plan = make_plan(&scopes, values.as_ref(), &state);
    if args.target.is_empty() {
        plan.items.extend(gone_targets(&file, &state));
    }
    let mut failed = Vec::new();
    let mut declined = false;
    let mut human_steps = Vec::new();
    if let (SyncCommand::Apply { yes, prune, .. }, Some(values)) = (command, &values) {
        let unread = scopes.iter().any(|s| matches!(s.found, Found::Unknown(_)));
        plan.changes
            .retain(|c| *prune || matches!(c.what, What::Set(_)));
        let nothing = plan.changes.is_empty() && plan.deploys.is_empty();
        if plan.blocked || unread {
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
        if !nothing {
            let lines = describe(&plan, &scopes);
            declined = !yes && !confirm("hoist sync apply", &lines)?;
            if !declined {
                let changes = std::mem::take(&mut plan.changes);
                let deploys = std::mem::take(&mut plan.deploys);
                let mut writer = Writer {
                    values,
                    state: &mut state,
                    path: &state_path,
                    dir: &folder(&path),
                    failed: Vec::new(),
                };
                writer.write_all(&mut scopes, &changes, &deploys)?;
                failed = writer.failed;
                plan = make_plan(&scopes, Some(values), &state);
                if args.target.is_empty() {
                    plan.items.extend(gone_targets(&file, &state));
                }
                human_steps = after_steps(&scopes, &changes, &failed);
            }
        }
    }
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
    let repo = || crate::repo::git::read_repo_local(&folder(path)).map(|(r, _)| (r.owner, r.name));
    let defaults = Defaults {
        repo: &repo,
        account: std::env::var("CLOUDFLARE_ACCOUNT_ID")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
    };
    let parsed = SyncFile::parse(&text, &file, &defaults)?;
    refuse_repo_secrets(&parsed, path, &file)?;
    Ok(parsed)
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

fn picked<'f>(file: &'f SyncFile, args: &SyncArgs) -> Result<Vec<&'f Target>, HoistError> {
    for want in &args.target {
        if !file.targets.iter().any(|t| t.place.picked_by(want)) {
            let ids: Vec<String> = file.targets.iter().map(|t| t.place.id()).collect();
            return Err(HoistError::Usage(format!(
                "--target {want}: no such target; this file has {}",
                ids.join(", ")
            )));
        }
    }
    let all = file.targets.iter();
    Ok(all
        .filter(|t| args.target.is_empty() || args.target.iter().any(|w| t.place.picked_by(w)))
        .collect())
}

/// Every value the picked targets need; each store is read once.
fn read_values(file: &SyncFile, targets: &[&Target], dir: &Path) -> Result<Values, HoistError> {
    let mut wanted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for s in targets.iter().flat_map(|t| &t.secrets) {
        wanted.entry(&s.store).or_default().insert(&s.key);
    }
    let mut out = Values::new();
    for (name, keys) in wanted {
        let keys: Vec<&str> = keys.into_iter().collect();
        for (key, value) in store::read(name, &file.stores[name], dir, &keys)? {
            out.insert((name.to_string(), key), value);
        }
    }
    Ok(out)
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

/// What differs, from what was read; no request and no write. `values` is `None` when hoist must
/// not read any.
fn make_plan<'a>(scopes: &[Scope<'a>], values: Option<&Values>, state: &State) -> Plan<'a> {
    let mut plan = Plan::default();
    for (i, scope) in scopes.iter().enumerate() {
        let Scope { target, found, .. } = scope;
        let place = &target.place;
        let live = match found {
            Found::Listed(live) => live,
            Found::Blocked(why) => {
                plan.blocked = true;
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
            let (action, reason) = judge(s, live, entry, values, state, &key);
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
        let Some(known) = known else { continue };
        let kept = |name: &String| target.secrets.iter().any(|s| &s.name == name);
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
) -> (Action, String) {
    let from = match s.key == s.name {
        true => format!("store `{}`", s.store),
        false => format!("store `{}`, key `{}`", s.store, s.key),
    };
    let there = live.get(&s.name);
    let Some(values) = values else {
        return match there {
            None => (Action::Create, format!("missing; value from {from}")),
            Some(_) => (
                Action::Unknown,
                "present; the value is not compared in an agent session".into(),
            ),
        };
    };
    let Some(value) = values.get(&(s.store.clone(), s.key.clone())) else {
        return (Action::Drift, format!("no value in {from}; add it there"));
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
    let mut lines = Vec::new();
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
    let restarts = |i: usize| {
        matches!(scopes[i].target.place, Place::Fly { deploy: true, .. })
            && (plan.deploys.contains(&i) || plan.changes.iter().any(|c| c.scope == i))
    };
    for (_, scope) in scopes.iter().enumerate().filter(|(i, _)| restarts(*i)) {
        lines.push(format!(
            "restart the machines of {}",
            scope.target.place.id()
        ));
    }
    lines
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
            if let Found::Unknown(why) | Found::Blocked(why) = &scope.found {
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
