//! `hoist sync` (spec §19) on fakes only: every store, every provider, state, prune and refusals.
#![cfg(unix)]

mod common;

use common::{FakeApi, RouteSpec, git, hoist, stub};
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Values that must never reach stdout, stderr or the state file.
const VALUES: [&str; 5] = [
    "s3cr3t-db",
    "s3cr3t-key",
    "s3cr3t-new",
    "s3cr3t-pem",
    "tok-3n",
];

/// A home with an `ee` file, and a git repo `acme/x` with `sync.toml`.
struct World {
    home: TempDir,
    repo: TempDir,
}

const EE: &str = "[stores.ee]\ntype = \"ee\"\nfile = \"app\"\n";

impl World {
    fn new(toml: &str) -> World {
        let w = World {
            home: tempfile::tempdir().unwrap(),
            repo: common::git_repo(),
        };
        fs::create_dir_all(w.home.path().join(".config/envvars")).unwrap();
        w.ee("export DB='s3cr3t-db'\nKEY=s3cr3t-key\n");
        w.toml(toml);
        w
    }

    fn ee(&self, text: &str) {
        fs::write(self.home.path().join(".config/envvars/app"), text).unwrap();
    }

    fn toml(&self, body: &str) {
        let text = format!("version = 1\nstore = \"ee\"\n{EE}{body}");
        fs::write(self.repo.path().join("sync.toml"), text).unwrap();
    }

    fn state_text(&self) -> String {
        let dir = self.home.path().join("state/hoist/sync");
        let mut files = fs::read_dir(dir).unwrap();
        let text = fs::read_to_string(files.next().unwrap().unwrap().path()).unwrap();
        assert!(files.next().is_none(), "one state file, no leftovers");
        text
    }

    fn run(&self, api: &FakeApi, args: &[&str], envs: &[(&str, &str)], code: i32) -> Value {
        let mut c = hoist();
        c.env("HOME", self.home.path())
            .env("XDG_STATE_HOME", self.home.path().join("state"))
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_REMOTE")
            .env_remove("CI")
            .env("HOIST_GITHUB_API", api.url())
            .env("HOIST_CLOUDFLARE_API", api.url())
            .env("HOIST_FLY_API", api.url())
            .env("HOIST_MAX_SLEEP_MS", "0")
            .env("GITHUB_TOKEN", "gh-tok-3n")
            .env("CLOUDFLARE_API_TOKEN", "cf-tok-3n")
            .env("CLOUDFLARE_ACCOUNT_ID", "acc")
            .env("FLY_API_TOKEN", "fly-tok-3n");
        for (k, v) in envs {
            c.env(k, v);
        }
        let out = c
            .current_dir(self.repo.path())
            .args(["--json", "-v", "sync"])
            .args(args)
            .assert()
            .code(code)
            .get_output()
            .clone();
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        for v in VALUES {
            assert!(!all.contains(v), "a value leaked: {all}");
        }
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("one JSON object: {all}"))
    }
}

fn api(routes: &[(&str, u16, &str)]) -> FakeApi {
    let specs: Vec<RouteSpec> = routes
        .iter()
        .map(|(k, s, b)| (*k, *s, *b, &[][..]))
        .collect();
    FakeApi::start(&specs)
}

fn item<'a>(r: &'a Value, key: &str) -> &'a Value {
    let items = r["items"].as_array().unwrap();
    items
        .iter()
        .find(|i| i["key"] == key)
        .unwrap_or_else(|| panic!("no item {key} in {r}"))
}

fn reason(r: &Value, key: &str) -> String {
    item(r, key)["reason"].as_str().unwrap().to_string()
}

/// The JSON bodies of every write, in order.
fn writes(api: &FakeApi) -> Vec<(String, Value)> {
    api.requests()
        .into_iter()
        .filter(|q| q.method != "GET")
        .map(|q| {
            let body = q.body.as_deref().unwrap_or("null");
            let body = serde_json::from_str(body).unwrap();
            (format!("{} {}", q.method, q.path), body)
        })
        .collect()
}

const WORKER: &str = "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\n\
                      secrets = [\"DB\", { name = \"STRIPE\", key = \"KEY\" }]\n";
const W_LIST: &str = "GET /accounts/acc/workers/scripts/api/secrets";
const W_BULK: &str = "PATCH /accounts/acc/workers/scripts/api/secrets-bulk";
const W_NONE: &str = r#"{"success":true,"result":[]}"#;
const W_BOTH: &str = r#"{"success":true,"result":[{"name":"DB","type":"secret_text"},{"name":"STRIPE","type":"secret_text"},{"name":"OTHER","type":"secret_text"}]}"#;
const OK: &str = r#"{"success":true,"result":[]}"#;

#[test]
fn a_worker_from_ee_plan_apply_then_in_sync_then_a_changed_value_then_prune() {
    let w = World::new(WORKER);
    let none = api(&[(W_LIST, 200, W_NONE)]);
    let r = w.run(&none, &["plan"], &[], 0);
    none.assert_only_get();
    assert_eq!(r["command"], "sync plan");
    assert_eq!(item(&r, "api/DB")["action"], "create");
    assert!(reason(&r, "api/STRIPE").contains("store `ee`, key `KEY`"));
    w.run(&none, &["check"], &[], 1);
    none.assert_only_get();

    let live = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "ok");
    let sent = writes(&live);
    assert_eq!(sent.len(), 1, "one request for all secrets");
    assert_eq!(format!("{} ", sent[0].0).trim(), W_BULK);
    assert_eq!(
        sent[0].1,
        serde_json::json!({"secrets": {
            "DB": {"name": "DB", "type": "secret_text", "text": "s3cr3t-db"},
            "STRIPE": {"name": "STRIPE", "type": "secret_text", "text": "s3cr3t-key"},
        }})
    );
    let state = w.state_text();
    assert!(VALUES.iter().all(|v| !state.contains(v)), "{state}");

    // In sync now: another apply writes nothing.
    let both = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    w.run(&both, &["check"], &[], 0);
    w.run(&both, &["apply", "--yes"], &[], 0);
    both.assert_only_get();

    // Only the changed value is written.
    w.ee("DB=s3cr3t-new\nKEY=s3cr3t-key\n");
    let r = w.run(&both, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "update");
    assert!(reason(&r, "api/DB").contains("changed since"));
    assert_eq!(item(&r, "api/STRIPE")["action"], "ok");
    w.run(&both, &["apply", "--yes"], &[], 0);
    assert_eq!(
        writes(&both)[0].1,
        serde_json::json!({"secrets": {"DB": {"name": "DB", "type": "secret_text", "text": "s3cr3t-new"}}})
    );

    // Dropped from the file: said, and deleted only with --prune. `OTHER` was never hoist's.
    w.toml("[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = [\"DB\"]\n");
    let r = w.run(&both, &["check"], &[], 1);
    assert_eq!(item(&r, "api/STRIPE")["action"], "drift");
    assert_eq!(
        r["items"].as_array().unwrap().len(),
        2,
        "OTHER is not mentioned"
    );
    let seen = writes(&both).len();
    w.run(&both, &["apply", "--yes"], &[], 1);
    assert_eq!(writes(&both).len(), seen, "nothing deleted without --prune");
    const LEFT: &str = r#"{"success":true,"result":[{"name":"DB","type":"secret_text"}]}"#;
    let prune = api(&[
        (W_LIST, 200, W_BOTH),
        (W_LIST, 200, LEFT),
        (W_BULK, 200, OK),
    ]);
    w.run(&prune, &["apply", "--yes", "--prune"], &[], 0);
    assert_eq!(
        writes(&prune)[0].1,
        serde_json::json!({"secrets": {"STRIPE": null}})
    );
}

#[test]
fn a_secret_this_computer_never_pushed_is_overwritten() {
    let w = World::new(WORKER);
    let live = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    let r = w.run(&live, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "update");
    assert!(reason(&r, "api/DB").contains("never pushed it"));
}

#[test]
fn a_refused_write_is_exit_1_hides_the_value_and_is_planned_again() {
    let w = World::new(WORKER);
    let no = r#"{"success":false,"errors":[{"message":"bad value s3cr3t-db"}]}"#;
    let live = api(&[(W_LIST, 200, W_NONE), (W_BULK, 400, no)]);
    let r = w.run(&live, &["apply", "--yes"], &[], 1);
    assert_eq!(item(&r, "api/DB")["action"], "drift");
    assert!(reason(&r, "api/DB").contains("[redacted]"), "{r}");
    let r = w.run(&live, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "create");
}

#[test]
fn nothing_is_written_without_an_answer_or_with_a_no() {
    let w = World::new(WORKER);
    let live = api(&[(W_LIST, 200, W_NONE), (W_BULK, 200, OK)]);
    let r = w.run(&live, &["apply"], &[], 3);
    assert!(r["error"]["message"].as_str().unwrap().contains("--yes"));
    let r = w.run(&live, &["apply"], &[("HOIST_ASSUME_TTY", "1")], 1);
    assert!(reason(&r, "api/DB").contains("declined"));
    live.assert_only_get();
}

#[test]
fn a_missing_value_or_target_stops_the_whole_apply() {
    let w = World::new(&format!(
        "{WORKER}[[target]]\ntype = \"fly\"\napp = \"gone\"\nsecrets = [\"DB\"]\n"
    ));
    w.ee("DB=s3cr3t-db\nKEY=\n");
    let live = api(&[(W_LIST, 200, W_NONE), (W_BULK, 200, OK)]);
    let r = w.run(&live, &["apply", "--yes"], &[], 1);
    live.assert_only_get();
    assert!(reason(&r, "api/STRIPE").contains("no value in store `ee`, key `KEY`"));
    assert!(reason(&r, "gone").contains("no Fly app `gone`"));
    // `--target` leaves the broken one out.
    w.ee("DB=s3cr3t-db\nKEY=s3cr3t-key\n");
    let ok = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    w.run(
        &ok,
        &["apply", "--yes", "--target", "cloudflare-worker/api"],
        &[],
        0,
    );
    assert_eq!(writes(&ok).len(), 1);
    let r = w.run(&ok, &["plan", "--target", "nope"], &[], 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("cloudflare-worker/api, fly/gone"), "{why}");
}

#[test]
fn an_unreadable_place_is_unknown_and_apply_writes_nothing() {
    let w = World::new(WORKER);
    let live = api(&[(W_LIST, 403, r#"{"errors":[{"message":"nope"}]}"#)]);
    let r = w.run(&live, &["check"], &[], 0);
    assert_eq!(item(&r, "api")["action"], "unknown");
    w.run(&live, &["apply", "--yes"], &[], 1);
    live.assert_only_get();
}

#[test]
fn an_agent_session_compares_names_only_and_cannot_apply() {
    let w = World::new(WORKER);
    // A store that fails when read proves that nothing is read.
    w.ee("source /nonexistent\n");
    let half = r#"{"success":true,"result":[{"name":"DB","type":"secret_text"}]}"#;
    let live = api(&[(W_LIST, 200, half), (W_BULK, 200, OK)]);
    for agent in ["CLAUDECODE", "CLAUDE_CODE_REMOTE"] {
        let r = w.run(&live, &["plan"], &[(agent, "1")], 0);
        assert_eq!(item(&r, "api/DB")["action"], "unknown");
        assert_eq!(item(&r, "api/STRIPE")["action"], "create");
        let r = w.run(&live, &["apply", "--yes"], &[(agent, "1")], 2);
        assert_eq!(r["human_steps"][0]["id"], "owner-only");
    }
    live.assert_only_get();
}

const GH: &str = "[[target]]\ntype = \"github\"\nsecrets = [\"DB\"]\n\
                  [[target]]\ntype = \"github\"\nenvironment = \"prod\"\nsecrets = [\"KEY\"]\n";
const PUBLIC: &str = r#"{"private":false,"owner":{"type":"Organization"}}"#;
const PK: &str = r#"{"key_id":"k1","key":"AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA="}"#;
const G_LIST: &str = "GET /repos/acme/x/actions/secrets";
const E_LIST: &str = "GET /repos/acme/x/environments/prod/secrets";

#[test]
fn github_seals_repo_and_environment_secrets_and_sees_a_change_from_outside() {
    let w = World::new(GH);
    let none = r#"{"total_count":0,"secrets":[]}"#;
    let db = r#"{"total_count":1,"secrets":[{"name":"DB","updated_at":"2026-12-26T10:00:00Z"}]}"#;
    let key = r#"{"total_count":1,"secrets":[{"name":"KEY","updated_at":"2026-12-26T10:00:00Z"}]}"#;
    let live = api(&[
        ("GET /repos/acme/x", 200, PUBLIC),
        (G_LIST, 200, none),
        (G_LIST, 200, db),
        (E_LIST, 200, none),
        (E_LIST, 200, key),
        ("GET /repos/acme/x/actions/secrets/public-key", 200, PK),
        (
            "GET /repos/acme/x/environments/prod/secrets/public-key",
            200,
            PK,
        ),
        ("PUT /repos/acme/x/actions/secrets/DB", 201, ""),
        ("PUT /repos/acme/x/environments/prod/secrets/KEY", 201, ""),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 0);
    assert_eq!(item(&r, "acme/x/DB")["kind"], "secret");
    assert_eq!(item(&r, "acme/x:prod/KEY")["kind"], "environment-secret");
    let sent = writes(&live);
    assert_eq!(sent.len(), 2);
    for (_, body) in &sent {
        assert_eq!(body["key_id"], "k1");
        assert!(!body.to_string().contains("s3cr3t"), "sealed: {body}");
    }

    let later = r#"{"secrets":[{"name":"DB","updated_at":"2026-12-27T00:00:00Z"}]}"#;
    let moved = api(&[
        ("GET /repos/acme/x", 200, PUBLIC),
        (G_LIST, 200, later),
        (E_LIST, 200, key),
    ]);
    let r = w.run(&moved, &["check"], &[], 1);
    assert!(reason(&r, "acme/x/DB").contains("changed outside hoist"));
    assert_eq!(item(&r, "acme/x:prod/KEY")["action"], "ok");
}

#[test]
fn github_refuses_a_private_repo_on_free_and_a_missing_environment() {
    let w = World::new(GH);
    let private = r#"{"private":true,"owner":{"type":"Organization"}}"#;
    let free = api(&[
        ("GET /repos/acme/x", 200, private),
        ("GET /orgs/acme", 200, r#"{"plan":{"name":"free"}}"#),
    ]);
    let r = w.run(&free, &["apply", "--yes"], &[], 1);
    free.assert_only_get();
    assert!(reason(&r, "acme/x").contains("GitHub Free"));
    let hidden = api(&[
        ("GET /repos/acme/x", 200, private),
        ("GET /orgs/acme", 200, "{}"),
    ]);
    let r = w.run(&hidden, &["plan"], &[], 0);
    assert!(reason(&r, "acme/x:prod").contains("allow_unknown_plan"));
    let public = api(&[
        ("GET /repos/acme/x", 200, PUBLIC),
        (G_LIST, 200, r#"{"secrets":[]}"#),
    ]);
    let r = w.run(&public, &["plan"], &[], 0);
    assert!(reason(&r, "acme/x:prod").contains("no environment `prod`"));
}

#[test]
fn environment_scope_refuses_repository_secrets() {
    let w = World::new(GH);
    let text = "[github]\nsecret_scope = \"environment\"\n";
    fs::write(w.repo.path().join("hoist.toml"), text).unwrap();
    let r = w.run(&api(&[]), &["plan"], &[], 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("secret_scope"), "{why}");
}

const FLY: &str = "[[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = [\"DB\"]\n";
const F_LIST: &str = "GET /apps/app1/secrets";
const F_SET: &str = "POST /apps/app1/secrets";
const F_DB: &str = r#"{"secrets":[{"name":"DB","digest":"d1"}]}"#;

fn fly_log(dir: &Path) -> Vec<String> {
    let log = fs::read_to_string(dir.join("fly.log")).unwrap_or_default();
    let args = |l: &str| l.split(" env:").next().unwrap().to_string();
    log.lines().map(args).collect()
}

#[test]
fn fly_stores_exact_values_in_one_request_then_restarts_once() {
    let w = World::new(FLY);
    // A value `fly secrets import` could not carry on one line.
    w.ee("DB='-----BEGIN\ns3cr3t-pem # \"x\"\n-----END'\n");
    let bin = tempfile::tempdir().unwrap();
    let ok = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", ok.to_str().unwrap())];
    let live = api(&[
        (F_LIST, 200, r#"{"secrets":null}"#),
        (F_LIST, 200, F_DB),
        (F_SET, 200, r#"{"version":2}"#),
    ]);
    w.run(&live, &["apply", "--yes"], &env, 0);
    assert_eq!(
        writes(&live)[0].1,
        serde_json::json!({"values": {"DB": "-----BEGIN\ns3cr3t-pem # \"x\"\n-----END"}})
    );
    assert_eq!(fly_log(bin.path()), ["secrets deploy -a app1"]);
    w.run(&live, &["apply", "--yes"], &env, 0);
    assert_eq!(fly_log(bin.path()).len(), 1, "in sync: no restart");
}

#[test]
fn a_failed_fly_restart_is_kept_for_the_next_apply() {
    let w = World::new(FLY);
    let bin = tempfile::tempdir().unwrap();
    let bad = stub(bin.path(), "fly", "echo unhealthy >&2; exit 1");
    let live = api(&[
        (F_LIST, 200, r#"{"secrets":[]}"#),
        (F_LIST, 200, F_DB),
        (F_SET, 200, "{}"),
    ]);
    let r = w.run(
        &live,
        &["apply", "--yes"],
        &[("HOIST_FLY", bad.to_str().unwrap())],
        1,
    );
    assert!(reason(&r, "app1").contains("unhealthy"), "{r}");
    assert_eq!(item(&r, "app1/DB")["action"], "ok");
    // Not in sync until the machines have it, though every value is stored.
    w.run(&live, &["check"], &[], 1);
    let good = stub(bin.path(), "fly", "exit 0");
    w.run(
        &live,
        &["apply", "--yes"],
        &[("HOIST_FLY", good.to_str().unwrap())],
        0,
    );
    assert_eq!(writes(&live).len(), 1, "the value is not sent again");
    w.run(&live, &["check"], &[], 0);
}

#[test]
fn a_refused_fly_write_restarts_nothing_and_deploy_false_never_does() {
    let w = World::new(FLY);
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let no = api(&[
        (F_LIST, 200, r#"{"secrets":[]}"#),
        (F_SET, 422, r#"{"error":"no"}"#),
    ]);
    w.run(&no, &["apply", "--yes"], &env, 1);
    let r = w.run(&no, &["plan"], &env, 0);
    assert_eq!(
        r["items"].as_array().unwrap().len(),
        1,
        "no restart planned: {r}"
    );
    w.toml(&FLY.replace("secrets =", "deploy = false\nsecrets ="));
    let live = api(&[
        (F_LIST, 200, r#"{"secrets":[]}"#),
        (F_LIST, 200, F_DB),
        (F_SET, 200, "{}"),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &env, 0);
    assert_eq!(r["human_steps"][0]["id"], "redeploy:fly/app1");
    assert!(fly_log(bin.path()).is_empty());
}

#[test]
fn pages_patches_only_its_environment() {
    let w = World::new(
        "[[target]]\ntype = \"cloudflare-pages\"\nproject = \"site\"\nenvironment = \"preview\"\n\
         secrets = [\"DB\"]\n",
    );
    let before = r#"{"result":{"deployment_configs":{"production":{"env_vars":{"DB":{"type":"secret_text"}}},"preview":{"env_vars":{"DB":{"type":"plain_text","value":"x"}}}}}}"#;
    let after = r#"{"result":{"deployment_configs":{"preview":{"env_vars":{"DB":{"type":"secret_text","value":""}}}}}}"#;
    let path = "/accounts/acc/pages/projects/site";
    let live = api(&[
        (&format!("GET {path}"), 200, before),
        (&format!("GET {path}"), 200, after),
        (&format!("PATCH {path}"), 200, r#"{"result":{}}"#),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 0);
    assert_eq!(item(&r, "site:preview/DB")["action"], "ok");
    assert_eq!(
        r["human_steps"][0]["id"],
        "redeploy:cloudflare-pages/site:preview"
    );
    assert_eq!(
        writes(&live)[0].1,
        serde_json::json!({"deployment_configs": {"preview": {"env_vars":
            {"DB": {"type": "secret_text", "value": "s3cr3t-db"}}}}})
    );
}

/// `sync plan` with one more store called `s` holding the Worker's `DB`.
fn with_store(store: &str, key: &str) -> World {
    World::new(&format!(
        "[stores.s]\n{store}\n[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\n\
         secrets = [{{ name = \"DB\", key = \"{key}\", store = \"s\" }}]\n"
    ))
}

fn pushed(w: &World, envs: &[(&str, &str)]) -> String {
    let live = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    w.run(&live, &["apply", "--yes"], envs, 0);
    let sent = writes(&live)[0].1["secrets"]["DB"]["text"].clone();
    sent.as_str().unwrap().to_string()
}

fn refused(w: &World, envs: &[(&str, &str)]) -> String {
    let none = api(&[]);
    let r = w.run(&none, &["plan"], envs, 3);
    assert!(none.requests().is_empty(), "refused before any request");
    r["error"]["message"].as_str().unwrap().to_string()
}

#[test]
fn a_dotenv_store_must_be_ignored_by_git() {
    let w = with_store("type = \"dotenv\"\nfile = \".env\"", "DB");
    fs::write(w.repo.path().join(".env"), "DB=\"s3cr3t-new\" # x\n").unwrap();
    assert!(refused(&w, &[]).contains("not ignored by git"));
    fs::write(w.repo.path().join(".gitignore"), ".env\n").unwrap();
    assert_eq!(pushed(&w, &[]), "s3cr3t-new");
    git(w.repo.path(), &["add", "-f", ".env"]);
    assert!(refused(&w, &[]).contains("git rm --cached"));
}

#[test]
fn a_command_store_gets_the_key_without_a_shell_and_no_token() {
    let bin = tempfile::tempdir().unwrap();
    let tool = stub(
        bin.path(),
        "tool",
        "[ -z \"$GITHUB_TOKEN$CLOUDFLARE_API_TOKEN$FLY_API_TOKEN\" ] || exit 9\n\
         [ \"$2\" = \"--id=prod/db:x\" ] || exit 8\necho s3cr3t-new",
    );
    let store = format!(
        "type = \"command\"\ncommand = [\"{}\", \"get\", \"--id={{key}}\"]",
        tool.display()
    );
    assert_eq!(pushed(&with_store(&store, "prod/db:x"), &[]), "s3cr3t-new");
    let why = refused(&with_store(&store, "other"), &[]);
    assert!(
        why.contains("key `other`") && why.contains("exit 8"),
        "{why}"
    );
}

#[test]
fn a_sops_store_runs_sops_with_your_key_and_not_in_ci() {
    let bin = tempfile::tempdir().unwrap();
    stub(
        bin.path(),
        "sops",
        "[ \"$SOPS_AGE_KEY\" = mine ] || exit 128\necho '{\"DB\":\"s3cr3t-new\",\"n\":{\"a\":1}}'",
    );
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let env = [("PATH", path.as_str()), ("SOPS_AGE_KEY", "mine")];
    let w = with_store("type = \"sops\"\nfile = \"p.sops.yaml\"", "DB");
    fs::write(w.repo.path().join("p.sops.yaml"), "DB: ENC[x]\n").unwrap();
    assert_eq!(pushed(&w, &env), "s3cr3t-new");
    let why = refused(&w, &[env[0]]);
    assert!(why.contains("your own age key"), "{why}");
    let why = refused(&w, &[env[0], env[1], ("CI", "true")]);
    assert!(why.contains("hoist secrets exec"), "{why}");
}

#[test]
fn an_env_store_reads_hoists_environment() {
    let w = with_store("type = \"env\"", "MY_DB");
    assert_eq!(pushed(&w, &[("MY_DB", "s3cr3t-new")]), "s3cr3t-new");
}

#[test]
fn a_missing_or_shell_only_ee_file_names_the_fix() {
    let w = World::new(WORKER);
    w.ee("DB=$(s3cr3t-db)\n");
    let why = refused(&w, &[]);
    assert!(
        why.contains("line 1") && why.contains("single quotes"),
        "{why}"
    );
    fs::remove_file(w.home.path().join(".config/envvars/app")).unwrap();
    assert!(refused(&w, &[]).contains("the file `app` that `ee` lists"));
}

#[test]
fn a_target_that_left_the_file_is_named_and_left_alone() {
    let w = World::new(WORKER);
    pushed_all(&w);
    w.toml(FLY);
    let live = api(&[(F_LIST, 200, F_DB)]);
    let r = w.run(&live, &["plan"], &[], 0);
    let gone = reason(&r, "cloudflare-worker/api@acc");
    assert!(
        gone.contains("2 secret(s)") && gone.contains("--prune"),
        "{gone}"
    );
}

fn pushed_all(w: &World) {
    let live = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    w.run(&live, &["apply", "--yes"], &[], 0);
}

#[test]
fn the_example_parses_and_the_schema_lists_its_keys() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(root.join("examples/sync.toml")).unwrap();
    let defaults = hoist::sync::config::Defaults {
        repo: &|| Ok(("acme".into(), "my-app".into())),
        account: Some("acc".into()),
    };
    let file = hoist::sync::config::SyncFile::parse(&text, "sync.toml", &defaults).unwrap();
    assert_eq!((file.stores.len(), file.targets.len()), (5, 5));
    let schema = fs::read_to_string(root.join("schema/sync.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema).unwrap();
    assert_eq!(schema["additionalProperties"], false);
    let doc: toml::Value = toml::from_str(&text).unwrap();
    for k in doc.as_table().unwrap().keys() {
        assert!(schema["properties"].get(k).is_some(), "{k}");
    }
    for t in doc["target"].as_array().unwrap() {
        for k in t.as_table().unwrap().keys() {
            let known = &schema["$defs"]["target"]["properties"];
            assert!(known.get(k).is_some(), "target.{k}");
        }
    }
}

#[test]
fn an_unreadable_repo_gets_no_secret() {
    let w = World::new("[[target]]\ntype = \"github\"\nsecrets = [\"DB\"]\n");
    // Its visibility decides whether any branch could read the secret (D-032).
    for (status, body) in [(500, "{}"), (403, "{}"), (200, "{}")] {
        let live = api(&[
            ("GET /repos/acme/x", status, body),
            (G_LIST, 200, r#"{"secrets":[]}"#),
        ]);
        let r = w.run(&live, &["apply", "--yes"], &[], 1);
        assert_eq!(item(&r, "acme/x")["action"], "unknown", "{status}: {r}");
        live.assert_only_get();
    }
}

#[test]
fn a_refused_update_does_not_forget_the_secret() {
    let w = World::new(WORKER);
    pushed_all(&w);
    w.ee("DB=s3cr3t-new\nKEY=s3cr3t-key\n");
    let no = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 400, r#"{"success":false}"#)]);
    w.run(&no, &["apply", "--yes"], &[], 1);
    let r = w.run(&no, &["plan"], &[], 0);
    assert!(reason(&r, "api/DB").contains("changed since"), "{r}");
    // Out of the file: still hoist's, so --prune deletes it.
    w.toml(&WORKER.replace("\"DB\", ", ""));
    let ok = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    w.run(&ok, &["apply", "--yes", "--prune"], &[], 0);
    assert_eq!(
        writes(&ok)[0].1,
        serde_json::json!({"secrets": {"DB": null}})
    );
}

#[test]
fn an_unclear_write_keeps_what_is_hoists_and_claims_nothing_else() {
    let gone = "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = []\n";
    let unclear = [(W_LIST, 200, W_BOTH), (W_BULK, 500, "{}")];
    // Pushed before: the update may have landed, the secret is hoist's either way.
    let w = World::new(WORKER);
    pushed_all(&w);
    w.ee("DB=s3cr3t-new\nKEY=s3cr3t-key\n");
    w.run(&api(&unclear), &["apply", "--yes"], &[], 1);
    let r = w.run(&api(&unclear), &["plan"], &[], 0);
    assert!(reason(&r, "api/DB").contains("not confirmed"), "{r}");
    w.toml(gone);
    let r = w.run(&api(&unclear), &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "drift");
    // There before hoist's first write, which may not have landed: said, never deleted.
    let w = World::new(WORKER);
    w.run(&api(&unclear), &["apply", "--yes"], &[], 1);
    w.toml(gone);
    let live = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    let r = w.run(&live, &["apply", "--yes", "--prune"], &[], 0);
    assert!(reason(&r, "api/DB").contains("hoist leaves it"), "{r}");
    live.assert_only_get();
}

#[test]
fn a_write_that_cannot_be_read_back_is_exit_1() {
    let w = World::new(WORKER);
    let live = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 500, "{}"),
        (W_BULK, 200, OK),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 1);
    assert_eq!(item(&r, "api")["action"], "drift");
    assert!(reason(&r, "api").contains("not confirmed"), "{r}");
    // The next apply writes them once more; dropped from the file they are hoist's to delete.
    let both = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    let r = w.run(&both, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "update");
    w.toml("[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = []\n");
    let r = w.run(&both, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "drift");
}

#[test]
fn prune_leaves_a_secret_someone_else_replaced() {
    let w = World::new(FLY);
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let live = api(&[
        (F_LIST, 200, r#"{"secrets":null}"#),
        (F_LIST, 200, F_DB),
        (F_SET, 200, r#"{"version":2}"#),
    ]);
    w.run(&live, &["apply", "--yes"], &env, 0);
    w.toml("[[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = []\n");
    let other = api(&[(
        F_LIST,
        200,
        r#"{"secrets":[{"name":"DB","digest":"other"}]}"#,
    )]);
    let r = w.run(&other, &["apply", "--yes", "--prune"], &env, 0);
    other.assert_only_get();
    assert!(reason(&r, "app1/DB").contains("hoist leaves it"), "{r}");
}

#[test]
fn the_fly_restart_never_uses_the_secrets_version_flyctl_saved() {
    let w = World::new(FLY);
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "echo \"$FLY_CONFIG_DIR\" >\"$0.config\"");
    let env = [
        ("HOIST_FLY", fly.to_str().unwrap()),
        ("FLY_CONFIG_DIR", "/the/operators/own"),
    ];
    let live = api(&[
        (F_LIST, 200, r#"{"secrets":null}"#),
        (F_LIST, 200, F_DB),
        (F_SET, 200, r#"{"version":2}"#),
    ]);
    w.run(&live, &["apply", "--yes"], &env, 0);
    let used = fs::read_to_string(bin.path().join("fly.config")).unwrap();
    let own = w.home.path().join("state/hoist/fly-config");
    assert_eq!(Path::new(used.trim()), own);
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&own).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}
