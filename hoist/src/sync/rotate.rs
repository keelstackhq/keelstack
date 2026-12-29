//! `hoist sync rotate` (spec §19.8): a new value into the store, then to every place `sync.toml`
//! uses it. The store has it first, so when a write fails, `hoist sync apply` finishes the job.

use super::access::Clients;
use super::config::{SecretRef, SyncFile, Target, new_key};
use super::infra::{Generate, Kind, Made, Resource};
use super::remote::{self, Found};
use super::state::{self, State};
use super::{
    Action, Change, Coming, FILE, HoistError, Item, Path, Place, Report, Scope, Secret, Values,
    What, Writer, after_steps, confirm, deploy_steps, finish, folder, item, load, make_plan,
    mark_declined, owner_only, store, target_item, waits,
};
use crate::cloudflare_write::revoke_token;
use crate::http::Fetched;
use crate::report::HumanStep;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read};

const NAME: &str = "sync rotate";
const MAX_STDIN: u64 = 1024 * 1024;

/// A store and a key in it.
type Id = (String, String);

/// Where a new value comes from.
enum Source<'a> {
    Generate(Generate),
    /// You: a prompt or stdin.
    Ask,
    /// A new access key of an R2 bucket.
    Key(&'a Resource),
}

/// One thing to rotate: a key of a store, or both halves of an access key.
struct Job<'a> {
    ids: Vec<Id>,
    source: Source<'a>,
}

impl Job<'_> {
    fn item(&self, action: Action, reason: impl Into<String>) -> Item {
        if let Source::Key(r) = self.source {
            return r.token_item(action, reason);
        }
        let (store, key) = &self.ids[0];
        Item {
            area: "sync".into(),
            kind: "new-secret".into(),
            key: format!("{store}/{key}"),
            action,
            reason: reason.into(),
            source: FILE.into(),
            verify: None,
        }
    }

    fn question(&self) -> String {
        let (store, key) = &self.ids[0];
        match &self.source {
            Source::Generate(g) => format!(
                "replace {store}/{key} with {}; what was encrypted or signed with the old value \
                 no longer opens",
                g.describe()
            ),
            Source::Ask => format!("replace {store}/{key} with the value you enter"),
            Source::Key(r) => format!(
                "make a new access key for R2 bucket `{}`, keep it in store `{store}`, and revoke \
                 the old one once every place has the new one",
                r.name
            ),
        }
    }
}

/// `(stdin, yes)` are the flags.
pub fn run(
    dir: &Path,
    names: &[String],
    file: Option<&Path>,
    (stdin, yes): (bool, bool),
    verbose: bool,
) -> Result<Report, HoistError> {
    if super::agent_session() {
        return Ok(owner_only(NAME));
    }
    let path = dir.join(file.unwrap_or(Path::new(FILE)));
    let file = load(&path)?;
    let jobs = jobs(&file, names)?;
    let asked = jobs.iter().filter(|j| matches!(j.source, Source::Ask));
    match (stdin, asked.count()) {
        (true, 1) if jobs.len() == 1 => {}
        (true, _) => {
            return Err(HoistError::Usage(
                "--stdin is the value of one secret; name one that hoist does not make itself"
                    .into(),
            ));
        }
        (false, 1..) if !std::io::stdin().is_terminal() => {
            return Err(HoistError::Usage(
                "stdin is not a terminal, so hoist cannot ask for the new value; pass --stdin and \
                 --yes to pipe it in"
                    .into(),
            ));
        }
        _ => {}
    }
    let dir = folder(&path);
    let ids: BTreeSet<&Id> = jobs.iter().flat_map(|j| &j.ids).collect();
    // Only these secrets: a rotation never writes anything else.
    let uses = |s: &&SecretRef| ids.contains(&(s.store.clone(), s.key.clone()));
    let targets: Vec<Target> = file
        .targets
        .iter()
        .map(|t| Target {
            place: t.place.clone(),
            secrets: t.secrets.iter().filter(uses).cloned().collect(),
            managed: Vec::new(),
        })
        .filter(|t| !t.secrets.is_empty())
        .collect();
    let old = read(&file, &dir, &ids)?;
    let state_path = state::path_for(&path)?;
    let mut state = State::load(&state_path)?;

    let clients = Clients::new(&[&file], &dir, true, verbose);
    let mut scopes = Vec::new();
    let mut stops = Vec::new();
    for target in &targets {
        let http = clients.get(remote::service(&target.place))?;
        let found = remote::read(&http, &target.place);
        match &found {
            Found::Listed(_) => {}
            Found::Absent(_) if waits(&target.place) => {}
            Found::Absent(why) | Found::Blocked(why) | Found::Unknown(why) => {
                stops.push(target_item(&target.place, Action::Drift, why));
            }
        }
        scopes.push(Scope {
            target,
            http: Some(http),
            found,
        });
    }
    // Per access key: its client, the permission groups and the tokens the new one replaces.
    let mut keys = Vec::new();
    for job in &jobs {
        let Source::Key(r) = job.source else { continue };
        let http = clients.get(r.service())?;
        let groups = crate::r2::permission_groups(&http)?;
        match tokens(&http, r)? {
            Ok(replaced) => keys.push((r, http, groups, replaced)),
            Err(why) => stops.push(job.item(Action::Drift, why)),
        }
    }
    if !stops.is_empty() {
        let mut report = finish(NAME, stops, Vec::new());
        report.exit_code = 1;
        report.hint = Some("nothing was changed: fix the items above first\n".into());
        return Ok(report);
    }

    let restart = |s: &Scope| {
        !matches!(s.found, Found::Absent(_))
            && matches!(s.target.place, Place::Fly { deploy: true, .. })
    };
    if let (Some(why), true) = (crate::fly::missing(), scopes.iter().any(restart)) {
        return Err(HoistError::Usage(format!("{why}; nothing was changed")));
    }

    let mut lines: Vec<String> = jobs.iter().map(Job::question).collect();
    for s in &scopes {
        if matches!(s.found, Found::Absent(_)) {
            continue;
        }
        let place = &s.target.place;
        lines.extend(
            s.target
                .secrets
                .iter()
                .map(|x| format!("update {}/{}", place.id(), x.name)),
        );
        if let Place::Fly { deploy: true, .. } = place {
            lines.push(format!("restart the machines of {}", place.id()));
        }
    }
    if !yes && !confirm("hoist sync rotate", &lines)? {
        let all = jobs.iter().map(|j| j.item(Action::Update, j.question()));
        let mut items: Vec<Item> = all.collect();
        mark_declined(&mut items);
        let mut report = finish(NAME, items, Vec::new());
        report.exit_code = report.exit_code.max(1);
        return Ok(report);
    }

    // Every value you type comes first: an empty one stops before the first write.
    let mut fresh: BTreeMap<&Id, Secret> = BTreeMap::new();
    for job in &jobs {
        let id = &job.ids[0];
        let value = match job.source {
            Source::Generate(g) => g.value()?,
            Source::Ask => ask(id, stdin, old.get(id))?,
            Source::Key(_) => continue,
        };
        fresh.insert(id, value);
    }
    let mut items = Vec::new();
    let mut failed = Vec::new();
    let mut steps = Vec::new();
    let mut keys = keys.into_iter();
    let mut replaced = Vec::new();
    for job in &jobs {
        let done = match job.source {
            Source::Key(r) => {
                let (_, http, groups, tokens) = keys.next().expect("one per access key");
                let made = Made {
                    resource: r,
                    http: Some(http),
                    items: Vec::new(),
                };
                let done = made
                    .mint(&groups, |name, pairs| {
                        let put = |pairs: &[(String, Secret)]| {
                            store::put(name, &file.stores[name], &dir, pairs)
                        };
                        put(pairs).inspect_err(|_| {
                            // Half a new pair would not work; the old one still does.
                            let back: Vec<(String, Secret)> = job
                                .ids
                                .iter()
                                .filter_map(|id| Some((id.1.clone(), copy(old.get(id)?))))
                                .collect();
                            let _ = put(&back);
                        })
                    })
                    .map_err(|i| *i);
                if done.is_ok() {
                    // The access key id is the token's id.
                    let foreign = old
                        .get(&job.ids[0])
                        .is_some_and(|id| tokens.iter().all(|t| t != id.expose()));
                    if foreign {
                        steps.push(HumanStep {
                            id: format!("revoke-other:{}", r.id()),
                            title: format!(
                                "the replaced access key of bucket `{}` does not belong to a token \
                                 named `{}`, so hoist leaves it. If it still exists, delete its \
                                 token once every place runs with the new key",
                                r.name,
                                r.token_name()
                            ),
                            url: TOKENS_URL.into(),
                            status: "confirm".into(),
                        });
                    }
                    replaced.push((r, made.http, tokens));
                }
                done
            }
            _ => {
                let (store, key) = &job.ids[0];
                let value = fresh.remove(&job.ids[0]).expect("made above");
                store::put(store, &file.stores[store], &dir, &[(key.clone(), value)])
                    .map_err(|e| job.item(Action::Drift, format!("failed: {e}")))
            }
        };
        if let Err(item) = done {
            failed.push(item);
            break;
        }
        let kept = format!("new value, kept in store `{}`", job.ids[0].0);
        items.push(job.item(Action::Ok, kept));
    }
    if !failed.is_empty() {
        let some = !items.is_empty();
        items.append(&mut failed);
        let old = replaced.iter().filter(|(_, _, tokens)| !tokens.is_empty());
        steps.extend(old.map(|(r, _, _)| still_works(r)));
        let mut report = finish(NAME, items, steps);
        report.exit_code = 1;
        if some {
            report.hint = Some(
                "no provider got a new value yet; `hoist sync apply` sends the ones that are in \
                 the store\n"
                    .into(),
            );
        }
        return Ok(report);
    }

    let values = read(&file, &dir, &ids)?;
    let mut changes = Vec::new();
    for (i, s) in scopes.iter().enumerate() {
        if let Found::Listed(_) = s.found {
            changes.extend(s.target.secrets.iter().map(|x| Change {
                scope: i,
                what: What::Set(x),
            }));
        }
    }
    let mut writer = Writer {
        values: &values,
        state: &mut state,
        path: &state_path,
        dir: &dir,
        failed: Vec::new(),
    };
    writer.write_all(&mut scopes, &changes, &BTreeSet::new())?;
    let failed = writer.failed;
    steps.extend(after_steps(&scopes, &changes, &failed));
    for (r, http, tokens) in replaced {
        // Something may still use the old key: it goes only when nothing can.
        let mine: BTreeSet<Id> = r.credentials().iter().flat_map(|c| c.refs()).collect();
        let open = scopes.iter().any(|s| {
            let uses = |x: &SecretRef| mine.contains(&(x.store.clone(), x.key.clone()));
            let id = format!("redeploy:{}", s.target.place.id());
            let label = s.target.place.label();
            s.target.secrets.iter().any(uses)
                && (steps.iter().any(|h| h.id == id)
                    || failed
                        .iter()
                        .any(|f| f.key == label || f.key.starts_with(&format!("{label}/"))))
        });
        let mut left = tokens.len();
        if let (false, Some(http)) = (open, &http) {
            left = tokens
                .iter()
                .filter(|id| revoke_token(http, id).is_err())
                .count();
        }
        if left > 0 {
            steps.push(still_works(r));
        }
    }
    steps.extend(deploy_steps(&scopes));
    let shown: BTreeSet<(String, String)> = scopes
        .iter()
        .flat_map(|s| {
            let of = |x: &SecretRef| item(&s.target.place, &x.name, Action::Ok, "");
            s.target.secrets.iter().map(of)
        })
        .map(|i| (i.kind, i.key))
        .collect();
    let plan = make_plan(&scopes, Some(&values), &state, &Coming::default());
    let same = |a: &Item, b: &Item| (&a.area, &a.kind, &a.key) == (&b.area, &b.kind, &b.key);
    items.extend(plan.items.into_iter().filter(|i| {
        let mine = i.kind == "sync-target" || shown.contains(&(i.kind.clone(), i.key.clone()));
        mine && !failed.iter().any(|f| same(f, i))
    }));
    let broken = !failed.is_empty();
    items.extend(failed);
    let mut report = finish(NAME, items, steps);
    if broken {
        report.hint = Some(
            "the new value is in the store; fix the items above, then `hoist sync apply` sends it \
             to the rest\n"
                .into(),
        );
    }
    Ok(report)
}

const TOKENS_URL: &str = "https://dash.cloudflare.com/profile/api-tokens";

fn still_works(r: &Resource) -> HumanStep {
    HumanStep {
        id: format!("revoke:{}", r.id()),
        title: format!(
            "the old access key of bucket `{}` still works. Once every place runs with the new \
             one, delete the older token named `{}`",
            r.name,
            r.token_name()
        ),
        url: TOKENS_URL.into(),
        status: "confirm".into(),
    }
}

fn copy(s: &Secret) -> Secret {
    Secret::from(s.expose())
}

/// The values of `ids`; a store that is not there yet is empty.
fn read(file: &SyncFile, dir: &Path, ids: &BTreeSet<&Id>) -> Result<Values, HoistError> {
    let mut by_store: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (store, key) in ids {
        by_store.entry(store).or_default().push(key);
    }
    let mut out = Values::new();
    for (name, keys) in by_store {
        for (key, value) in store::read(name, &file.stores[name], dir, &keys)? {
            out.insert((name.to_string(), key), value);
        }
    }
    Ok(out)
}

/// The ids of the tokens behind the bucket's access keys, or why they cannot be listed.
fn tokens(
    http: &crate::http::Http,
    r: &Resource,
) -> Result<Result<Vec<String>, String>, HoistError> {
    let name = r.token_name();
    Ok(match http.get_all("/user/tokens", None)? {
        Fetched::Ok(serde_json::Value::Array(list)) => Ok(list
            .iter()
            .filter(|t| t["name"] == name.as_str())
            .filter_map(|t| t["id"].as_str().map(str::to_string))
            .collect()),
        Fetched::Forbidden(why) => Err(why),
        _ => Err("cannot list the API tokens".into()),
    })
}

/// Whether the prompt took only the first line of a pasted key: it reads one line, and that line would
/// replace the key in use.
fn cut_short(value: &Secret) -> bool {
    value.expose().trim_start().starts_with("-----BEGIN")
}

/// The new value from a hidden prompt or stdin. Never from the environment: a shell that sourced
/// the store's file has the old value there.
fn ask(id: &Id, stdin: bool, old: Option<&Secret>) -> Result<Secret, HoistError> {
    let (_, key) = id;
    let value = match stdin {
        true => {
            let mut text = zeroize::Zeroizing::new(String::with_capacity(64 * 1024));
            std::io::stdin()
                .take(MAX_STDIN)
                .read_to_string(&mut text)
                .map_err(|_| HoistError::Usage("stdin is not UTF-8 text".into()))?;
            let line = text.strip_suffix('\n').unwrap_or(&text);
            Secret::from(line.strip_suffix('\r').unwrap_or(line))
        }
        false => rpassword::prompt_password(format!("new value for {key}: "))
            .map(Secret::from)
            .map_err(|e| HoistError::Io(format!("cannot read the value ({})", e.kind())))?,
    };
    if !stdin && cut_short(&value) {
        return Err(HoistError::Usage(format!(
            "the prompt reads one line, and this value has several; nothing was changed. Pipe it \
             in: `hoist sync rotate {key} --stdin --yes < key.pem`"
        )));
    }
    if value.expose().is_empty() {
        return Err(HoistError::Usage(format!(
            "the new value of {key} is empty; nothing was changed"
        )));
    }
    if old.is_some_and(|o| o.expose() == value.expose()) {
        return Err(HoistError::Usage(format!(
            "that is the value {key} already has; make a new one at its provider first. Nothing \
             was changed"
        )));
    }
    Ok(value)
}

/// What `names` stand for. A name that fits nothing is never repeated: it may be a pasted value.
fn jobs<'a>(file: &'a SyncFile, names: &[String]) -> Result<Vec<Job<'a>>, HoistError> {
    let secrets = || file.targets.iter().flat_map(|t| &t.secrets);
    let keyed = |r: &Resource| {
        let prefix = r.credentials().map(|c| c.prefix.clone())?;
        Some(format!("{prefix} (R2 bucket `{}`)", r.name))
    };
    let mut known: Vec<String> = secrets().map(|s| s.name.clone()).collect();
    known.extend(file.resources.iter().filter_map(keyed));
    known.sort();
    known.dedup();
    let known = known.join(", ");
    if names.is_empty() {
        return Err(HoistError::Usage(format!(
            "which secret? `hoist sync rotate NAME`; sync.toml has {known}"
        )));
    }
    let mut jobs: Vec<Job> = Vec::new();
    for (n, want) in names.iter().enumerate() {
        let own = secrets().any(|s| s.name == *want || s.key == *want);
        let mut managed = file.targets.iter().flat_map(|t| &t.managed);
        if let (false, Some(m)) = (own, managed.find(|m| m.name == *want)) {
            return Err(HoistError::Usage(format!(
                "`{}` manages {}, so hoist sync never writes it; replace it with that tool",
                m.by, m.name
            )));
        }
        let id = |s: &SecretRef| (s.store.clone(), s.key.clone());
        let mut ids: Vec<Id> = secrets()
            .filter(|s| s.name == *want || format!("{}/{}", s.store, s.key) == *want)
            .map(id)
            .collect();
        if ids.is_empty() {
            ids = secrets().filter(|s| s.key == *want).map(id).collect();
        }
        ids.sort();
        ids.dedup();
        let key = file.resources.iter().find(|r| {
            let Some(c) = r.credentials() else {
                return false;
            };
            *want == c.prefix
                || *want == r.id()
                || c.keys().contains(want)
                || (!ids.is_empty() && ids.iter().all(|id| c.refs().any(|k| k == *id)))
        });
        let job = match (key, ids.as_slice()) {
            (Some(r), _) => {
                debug_assert!(matches!(r.kind, Kind::R2 { .. }));
                let c = r.credentials().expect("found by them");
                let [.., id, secret] = c.keys();
                Job {
                    ids: [id, secret].map(|k| (c.store.clone(), k)).into(),
                    source: Source::Key(r),
                }
            }
            (None, []) => {
                return Err(HoistError::Usage(format!(
                    "sync.toml has no secret with the name given as number {}; it has {known}. A \
                     new value never goes on the command line: hoist asks for it",
                    n + 1
                )));
            }
            (None, [one]) => {
                let cfg = &file.stores[&one.0];
                cfg.takes_values()
                    .and_then(|()| new_key(cfg, &one.1))
                    .map_err(|why| {
                        HoistError::Usage(format!(
                            "{}/{}: {why}, or change the value there yourself and run `hoist sync \
                             apply`",
                            one.0, one.1
                        ))
                    })?;
                let made = secrets().find(|s| id(s) == *one && s.generate.is_some());
                Job {
                    source: match made.and_then(|s| s.generate) {
                        Some(g) => Source::Generate(g),
                        None => Source::Ask,
                    },
                    ids: vec![one.clone()],
                }
            }
            (None, many) => {
                let all: Vec<String> = many.iter().map(|(s, k)| format!("{s}/{k}")).collect();
                return Err(HoistError::Usage(format!(
                    "{want} stands for {} different values; name one of {}",
                    many.len(),
                    all.join(", ")
                )));
            }
        };
        if !jobs.iter().any(|j| j.ids == job.ids) {
            jobs.push(job);
        }
    }
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_of_a_pem_is_no_value() {
        for (value, cut) in [
            ("-----BEGIN X-----", true),
            ("  -----BEGIN X Y-----", true),
            ("abc-----BEGIN", false),
            ("s3cr3t", false),
        ] {
            assert_eq!(cut_short(&Secret::from(value)), cut, "{value}");
        }
    }
}
