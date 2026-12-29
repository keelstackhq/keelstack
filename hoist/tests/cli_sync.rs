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
        self.feed(api, args, envs, "", code)
    }

    /// `run` with something on stdin.
    fn feed(
        &self,
        api: &FakeApi,
        args: &[&str],
        envs: &[(&str, &str)],
        stdin: &str,
        code: i32,
    ) -> Value {
        let mut c = hoist();
        c.write_stdin(stdin);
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
fn without_flyctl_a_fly_app_gets_no_value_that_its_machines_would_miss() {
    let w = World::new(FLY);
    w.ee("DB=s3cr3t-db\n");
    let env = [("HOIST_FLY", "/no/such/fly")];
    let live = api(&[(F_LIST, 200, r#"{"secrets":null}"#)]);
    w.run(&live, &["plan"], &env, 0);
    w.run(&live, &["apply", "--yes"], &env, 3);
    w.run(&live, &["rotate", "DB", "--yes", "--stdin"], &env, 3);
    live.assert_only_get();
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
fn a_shell_only_ee_file_names_the_fix_and_a_missing_one_is_empty() {
    let w = World::new(WORKER);
    w.ee("DB=$(s3cr3t-db)\n");
    let why = refused(&w, &[]);
    assert!(
        why.contains("line 1") && why.contains("single quotes"),
        "{why}"
    );
    // One that does not exist yet has no value: a file someone else wrote can be planned at once.
    fs::remove_file(w.home.path().join(".config/envvars/app")).unwrap();
    let both = api(&[(W_LIST, 200, W_BOTH)]);
    let r = w.run(&both, &["check"], &[], 0);
    assert!(reason(&r, "api/DB").contains("hoist leaves it as it is"));
    let none = api(&[(W_LIST, 200, W_NONE)]);
    let r = w.run(&none, &["apply", "--yes"], &[], 1);
    assert!(reason(&r, "api/DB").contains("no value in store `ee`"));
    none.assert_only_get();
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
        cloudflare: Default::default(),
        account: Some("acc".into()),
        wrangler: &|_| Ok(serde_json::json!({"r2_buckets": [{"bucket_name": "my-app-assets"}]})),
    };
    let file = hoist::sync::config::SyncFile::parse(&text, "sync.toml", &defaults).unwrap();
    assert_eq!((file.stores.len(), file.targets.len()), (5, 5));
    assert_eq!(file.resources.len(), 7);
    let schema = fs::read_to_string(root.join("schema/sync.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema).unwrap();
    assert_eq!(schema["additionalProperties"], false);
    let doc: toml::Value = toml::from_str(&text).unwrap();
    for k in doc.as_table().unwrap().keys() {
        assert!(schema["properties"].get(k).is_some(), "{k}");
    }
    for k in doc["cloudflare"].as_table().unwrap().keys() {
        assert!(schema["$defs"]["cloudflare"]["properties"].get(k).is_some());
    }
    assert!(!file.cloudflare.permissions.is_empty());
    for table in ["target", "resource"] {
        for t in doc[table].as_array().unwrap() {
            for k in t.as_table().unwrap().keys() {
                let known = &schema["$defs"][table]["properties"];
                assert!(known.get(k).is_some(), "{table}.{k}");
            }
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

const R2: &str = "GET /accounts/acc/r2/buckets/uploads";
const R2_NEW: &str = "POST /accounts/acc/r2/buckets";
const NOT_FOUND: (u16, &str) = (404, r#"{"success":false,"errors":[{"message":"no"}]}"#);
const BUCKET: &str = r#"{"success":true,"result":{"name":"uploads"}}"#;

#[test]
fn missing_resources_are_created_once_and_never_deleted() {
    let w = World::new(
        "[[resource]]\ntype = \"wrangler\"\n\
         [[resource]]\ntype = \"cloudflare-r2\"\nname = \"uploads\"\nlocation = \"weur\"\ncors_origins = [\"https://a.example\"]\n\
         [[resource]]\ntype = \"cloudflare-kv\"\nname = \"cache\"\n\
         [[resource]]\ntype = \"cloudflare-pages-project\"\nname = \"site\"\n",
    );
    fs::write(
        w.repo.path().join("wrangler.jsonc"),
        r#"{ // the Worker's bindings
            "r2_buckets": [{"binding": "U", "bucket_name": "uploads"}],
            "d1_databases": [{"binding": "D", "database_name": "app"}],
            "queues": {"producers": [{"binding": "Q", "queue": "jobs"}]}
        }"#,
    )
    .unwrap();
    const KV: &str = "GET /accounts/acc/storage/kv/namespaces";
    const D1: &str = "GET /accounts/acc/d1/database";
    const QUEUES: &str = "GET /accounts/acc/queues";
    const SITE: &str = "GET /accounts/acc/pages/projects/site";
    const CORS: &str = "GET /accounts/acc/r2/buckets/uploads/cors";
    const CORS_SET: &str = "PUT /accounts/acc/r2/buckets/uploads/cors";
    const LIFE: &str = "GET /accounts/acc/r2/buckets/uploads/lifecycle";
    let (gone, no) = NOT_FOUND;
    let page = |list: &str| {
        format!(
            r#"{{"success":true,"result":[{list}],"result_info":{{"page":1,"per_page":20,"total_pages":1}}}}"#
        )
    };
    let rule = r#"{"success":true,"result":{"rules":[{"id":"hoist: cors","allowed":{"origins":["https://a.example"],"methods":["GET","PUT","HEAD"],"headers":["content-type"]},"maxAgeSeconds":3600}]}}"#;
    let (none, kv, d1, queue) = (
        page(""),
        page(r#"{"id":"kv-id","title":"cache"}"#),
        page(r#"{"uuid":"d1-id","name":"app"}"#),
        page(r#"{"queue_id":"q-id","queue_name":"jobs"}"#),
    );
    let site = r#"{"success":true,"result":{"name":"site","production_branch":"trunk"}}"#;
    let empty = api(&[
        (R2, gone, no),
        (KV, 200, &none),
        (D1, 200, &none),
        (QUEUES, 200, &none),
        (SITE, gone, no),
    ]);
    // An agent may plan it, too: names only.
    let r = w.run(&empty, &["plan"], &[("CLAUDECODE", "1")], 0);
    empty.assert_only_get();
    for key in ["uploads", "cache", "app", "jobs", "site"] {
        assert_eq!(item(&r, key)["action"], "create", "{key}");
    }
    w.run(&empty, &["check"], &[], 1);

    let live = api(&[
        (R2, gone, no),
        (R2, 200, BUCKET),
        (KV, 200, &none),
        (KV, 200, &kv),
        (D1, 200, &none),
        (D1, 200, &d1),
        (QUEUES, 200, &none),
        (QUEUES, 200, &queue),
        (SITE, gone, no),
        (SITE, 200, site),
        (CORS, gone, no),
        (CORS, 200, rule),
        (LIFE, gone, no),
        (R2_NEW, 200, OK),
        (CORS_SET, 200, OK),
        ("POST /accounts/acc/storage/kv/namespaces", 200, OK),
        ("POST /accounts/acc/d1/database", 200, OK),
        ("POST /accounts/acc/queues", 200, OK),
        ("POST /accounts/acc/pages/projects", 200, OK),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 0);
    assert!(reason(&r, "cache").contains("kv-id"), "{r}");
    assert!(reason(&r, "app").contains("d1-id"), "{r}");
    let sent = writes(&live);
    let body = |path: &str| &sent.iter().find(|(p, _)| p == path).unwrap().1;
    assert_eq!(
        body(R2_NEW),
        &serde_json::json!({"name": "uploads", "locationHint": "weur"})
    );
    assert_eq!(
        body("POST /accounts/acc/storage/kv/namespaces"),
        &serde_json::json!({"title": "cache"})
    );
    assert_eq!(
        body("POST /accounts/acc/queues"),
        &serde_json::json!({"queue_name": "jobs"})
    );
    assert_eq!(
        body("POST /accounts/acc/pages/projects"),
        &serde_json::json!({"name": "site", "production_branch": "main"})
    );
    let seen = sent.len();
    // In sync: nothing more. Out of the file: not mentioned, not deleted.
    w.run(&live, &["apply", "--yes", "--prune"], &[], 0);
    w.toml("[[resource]]\ntype = \"cloudflare-kv\"\nname = \"cache\"\n");
    w.run(&live, &["apply", "--yes", "--prune"], &[], 0);
    assert_eq!(writes(&live).len(), seen);
}

#[test]
fn a_failed_resource_stops_before_any_secret_is_made_or_sent() {
    let w = World::new(
        "[[resource]]\ntype = \"fly-app\"\nname = \"app1\"\norg = \"acme\"\n\
         [[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = [\"DB\", { name = \"S\", generate = \"hex\" }]\n",
    );
    let (gone, no) = NOT_FOUND;
    let taken = api(&[
        ("GET /apps/app1", gone, no),
        (F_LIST, gone, no),
        (
            "POST /apps",
            422,
            r#"{"error":"Name has already been taken"}"#,
        ),
    ]);
    let r = w.run(&taken, &["plan"], &[], 0);
    assert_eq!(item(&r, "app1/DB")["action"], "create");
    assert_eq!(item(&r, "ee/S")["action"], "create");
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let r = w.run(&taken, &["apply", "--yes"], &env, 1);
    assert!(reason(&r, "app1").contains("already been taken"), "{r}");
    assert_eq!(writes(&taken).len(), 1);
    let store = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
    assert!(!store.contains("S="), "no value was made");
}

#[test]
fn a_new_app_gets_its_secrets_and_a_generated_one_is_kept_first() {
    let w = World::new(
        "[[resource]]\ntype = \"fly-app\"\nname = \"app1\"\norg = \"acme\"\n\
         [[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = [\"DB\", { name = \"S\", generate = \"hex\", bytes = 16 }]\n",
    );
    // No newline at the end of the store's file: the new line must not join the last one.
    w.ee("DB=s3cr3t-db");
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let (gone, no) = NOT_FOUND;
    let both = r#"{"secrets":[{"name":"DB","digest":"d1"},{"name":"S","digest":"s1"}]}"#;
    let live = api(&[
        ("GET /apps/app1", gone, no),
        (
            "GET /apps/app1",
            200,
            r#"{"name":"app1","organization":{"slug":"acme"}}"#,
        ),
        (F_LIST, gone, no),
        (F_LIST, 200, r#"{"secrets":null}"#),
        (F_LIST, 200, both),
        ("POST /apps", 201, "{}"),
        (F_SET, 200, r#"{"version":1}"#),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &env, 0);
    let sent = writes(&live);
    assert_eq!(
        sent[0].1,
        serde_json::json!({"app_name": "app1", "org_slug": "acme"})
    );
    let value = sent[1].1["values"]["S"].as_str().unwrap().to_string();
    assert_eq!(value.len(), 32);
    assert!(!r.to_string().contains(&value) && !w.state_text().contains(&value));
    let store = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
    assert_eq!(store, format!("DB=s3cr3t-db\nexport S='{value}'\n"));
    // It is a value like any other now.
    w.run(&live, &["apply", "--yes"], &env, 0);
    assert_eq!(writes(&live).len(), 2);

    // The store lost it while it is in use: never replaced by a new one.
    w.ee("DB=s3cr3t-db\n");
    let r = w.run(&live, &["apply", "--yes"], &env, 1);
    assert!(
        reason(&r, "app1/S").contains("put the value in use there"),
        "{r}"
    );
    assert_eq!(writes(&live).len(), 2);
}

#[test]
fn a_generated_value_is_not_made_for_only_some_of_its_targets() {
    let two = "[[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = [{ name = \"S\", generate = \"hex\" }]\n\
               [[target]]\ntype = \"fly\"\napp = \"app2\"\nsecrets = [\"S\"]\n";
    let w = World::new(two);
    let live = api(&[(F_LIST, 200, r#"{"secrets":null}"#)]);
    let args = ["apply", "--yes", "--target", "fly/app1"];
    let r = w.run(&live, &args, &[], 1);
    live.assert_only_get();
    assert!(reason(&r, "app1/S").contains("fly/app2 uses it too"), "{r}");
}

#[test]
fn a_new_value_goes_into_a_new_env_file_a_sops_file_or_a_command() {
    let bin = tempfile::tempdir().unwrap();
    let sops = "type = \"sops\"\nfile = \"s.yaml\"\n";
    let cmd =
        "type = \"command\"\ncommand = [\"./get\", \"{key}\"]\nwrite = [\"./put\", \"{key}\"]\n";
    let env = "type = \"dotenv\"\nfile = \".env.new\"\n";
    for store in [sops, cmd, env] {
        let w = with_store(store, "S");
        let dir = w.repo.path();
        fs::write(dir.join(".gitignore"), ".env*\n").unwrap();
        fs::write(dir.join("s.yaml"), "x: y\n").unwrap();
        stub(dir, "get", "cat \"kept-$1\" 2>/dev/null || true");
        stub(dir, "put", "cat >\"kept-$1\"");
        // `sops set --value-stdin -- FILE ["S"]`, then `sops decrypt`.
        let body = format!(
            "case $1 in set) printf '{{\"S\":%s}}' \"$(cat)\" >{0}/kept;; *) cat {0}/kept 2>/dev/null || echo '{{}}';; esac",
            dir.display()
        );
        stub(bin.path(), "sops", &body);
        let text = fs::read_to_string(dir.join("sync.toml")).unwrap();
        let text = text.replace("key = \"S\"", "key = \"S\", generate = \"base64url\"");
        assert!(text.contains("generate"), "{text}");
        fs::write(dir.join("sync.toml"), text).unwrap();
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap()
        );
        let sent = pushed(&w, &[("PATH", &path)]);
        assert_eq!(sent.len(), 43, "{store}: 32 bytes as base64url");
        let log = fs::read_to_string(bin.path().join("sops.log")).unwrap_or_default();
        assert!(!log.contains(&sent), "never an argument");
        if store == env {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join(".env.new");
            assert_eq!(fs::read_to_string(&file).unwrap(), format!("S='{sent}'\n"));
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}

const GROUPS: &str = r#"{"success":true,"result":[{"id":"g1","name":"Workers R2 Storage Bucket Item Read"},{"id":"g2","name":"Workers R2 Storage Bucket Item Write"}]}"#;
const TOKENS: &str = "GET /user/tokens";
const NO_TOKENS: &str =
    r#"{"success":true,"result":[],"result_info":{"page":1,"per_page":20,"total_pages":1}}"#;
const ITS_TOKEN: &str = r#"{"success":true,"result":[{"id":"tid","name":"hoist:sync:acc:r2:uploads"}],"result_info":{"page":1,"per_page":20,"total_pages":1}}"#;
const KEYED: &str = "[[resource]]\ntype = \"cloudflare-r2\"\nname = \"uploads\"\ncredentials = \"UP\"\n\
                     [[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = [\"UP_ACCESS_KEY_ID\", \"UP_SECRET_ACCESS_KEY\"]\n";

#[test]
fn a_bucket_gets_an_access_key_that_goes_to_the_store_and_the_target() {
    let w = World::new(KEYED);
    let (gone, no) = NOT_FOUND;
    let listed = r#"{"success":true,"result":[{"name":"UP_ACCESS_KEY_ID"},{"name":"UP_SECRET_ACCESS_KEY"}]}"#;
    let live = api(&[
        (R2, gone, no),
        (R2, 200, BUCKET),
        ("GET /accounts/acc/r2/buckets/uploads/cors", gone, no),
        ("GET /accounts/acc/r2/buckets/uploads/lifecycle", gone, no),
        (TOKENS, 200, NO_TOKENS),
        (TOKENS, 200, ITS_TOKEN),
        ("GET /user/tokens/permission_groups", 200, GROUPS),
        (R2_NEW, 200, OK),
        (
            "POST /user/tokens",
            200,
            r#"{"success":true,"result":{"id":"tid","value":"tok-3n-new"}}"#,
        ),
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, listed),
        (W_BULK, 200, OK),
    ]);
    w.run(&live, &["apply", "--yes"], &[], 0);
    let sent = writes(&live);
    let paths: Vec<&str> = sent.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, [R2_NEW, "POST /user/tokens", W_BULK]);
    let policy = sent[1].1["policies"][0]["resources"].to_string();
    assert!(policy.contains("acc_default_uploads"), "one bucket only");
    let secrets = &sent[2].1["secrets"];
    assert_eq!(secrets["UP_ACCESS_KEY_ID"]["text"], "tid");
    let key = secrets["UP_SECRET_ACCESS_KEY"]["text"].as_str().unwrap();
    let store = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
    assert!(store.contains(&format!("export UP_SECRET_ACCESS_KEY='{key}'\n")));
    assert!(store.contains("export UP_ENDPOINT='https://acc.r2.cloudflarestorage.com'\n"));
    assert!(store.contains("export UP_ACCOUNT_ID='acc'\n"));
    w.run(&live, &["check"], &[], 0);

    // The store lost it: Cloudflare cannot show it again, so hoist says what to do.
    w.ee("DB=x\n");
    let r = w.run(&live, &["apply", "--yes"], &[], 1);
    assert!(
        reason(&r, "hoist:sync:acc:r2:uploads").contains("delete the token"),
        "{r}"
    );
    assert_eq!(writes(&live).len(), 3);
}

#[test]
fn an_access_key_the_store_did_not_take_is_revoked() {
    let w = World::new(&KEYED.replace(
        "credentials = \"UP\"",
        "credentials = \"UP\"\nstore = \"c\"",
    ));
    let text = fs::read_to_string(w.repo.path().join("sync.toml")).unwrap();
    let store = "[stores.c]\ntype = \"command\"\ncommand = [\"true\", \"{key}\"]\nwrite = [\"false\", \"{key}\"]\n";
    fs::write(w.repo.path().join("sync.toml"), format!("{text}{store}")).unwrap();
    let (gone, no) = NOT_FOUND;
    let live = api(&[
        (R2, 200, BUCKET),
        ("GET /accounts/acc/r2/buckets/uploads/cors", gone, no),
        ("GET /accounts/acc/r2/buckets/uploads/lifecycle", gone, no),
        (TOKENS, 200, NO_TOKENS),
        ("GET /user/tokens/permission_groups", 200, GROUPS),
        (
            "POST /user/tokens",
            200,
            r#"{"success":true,"result":{"id":"tid","value":"tok-3n-new"}}"#,
        ),
        ("DELETE /user/tokens/tid", 200, OK),
        (W_LIST, 200, W_NONE),
    ]);
    let args = ["apply", "--yes", "--target", "cloudflare-r2/uploads"];
    let r = w.run(&live, &args, &[], 1);
    assert!(
        reason(&r, "hoist:sync:acc:r2:uploads").contains("was revoked"),
        "{r}"
    );
    assert_eq!(writes(&live)[1].0, "DELETE /user/tokens/tid");
}

#[test]
fn a_worker_that_is_not_deployed_yet_waits_and_the_rest_goes_on() {
    let kv = "[[resource]]\ntype = \"cloudflare-kv\"\nname = \"cache\"\n";
    let w = World::new(&format!("{kv}{WORKER}"));
    let (gone, no) = NOT_FOUND;
    let live = api(&[
        (W_LIST, gone, no),
        ("GET /accounts/acc/storage/kv/namespaces", 200, NO_TOKENS),
        (
            "GET /accounts/acc/storage/kv/namespaces",
            200,
            r#"{"success":true,"result":[{"id":"i","title":"cache"}],"result_info":{"page":1,"per_page":20,"total_pages":1}}"#,
        ),
        ("POST /accounts/acc/storage/kv/namespaces", 200, OK),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 2);
    assert_eq!(item(&r, "cache")["action"], "ok");
    assert_eq!(item(&r, "api")["action"], "pending");
    assert_eq!(r["human_steps"][0]["id"], "deploy:cloudflare-worker/api");
    assert_eq!(writes(&live).len(), 1);
}

#[test]
fn a_bucket_set_up_in_hoist_toml_is_not_set_up_here_too() {
    let w = World::new(KEYED);
    let text = "[cloudflare.r2]\nbucket = \"uploads\"\nretention_days = 3\n";
    fs::write(w.repo.path().join("hoist.toml"), text).unwrap();
    let r = w.run(&api(&[]), &["plan"], &[], 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("one of the two files"), "{why}");
}

#[test]
fn rotate_changes_a_value_in_its_store_and_everywhere_it_is_used_and_nothing_else() {
    let w = World::new(&format!(
        "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\n\
         secrets = [\"DB\", {{ name = \"STRIPE\", key = \"KEY\" }}]\n{FLY}"
    ));
    w.ee("export DB='s3cr3t-db' # the db\nKEY=s3cr3t-key\n");
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    // A shell that sourced the store has the old value: hoist must not take it for the new one.
    let env = [("HOIST_FLY", fly.to_str().unwrap()), ("DB", "s3cr3t-db")];
    let live = api(&[
        (W_LIST, 200, W_BOTH),
        (F_LIST, 200, F_DB),
        (W_BULK, 200, OK),
        (F_SET, 200, r#"{"version":2}"#),
    ]);
    let args = ["rotate", "DB", "--stdin", "--yes"];
    let r = w.feed(&live, &args, &env, "s3cr3t-new\n", 0);
    assert_eq!(item(&r, "ee/DB")["action"], "ok");
    assert_eq!(item(&r, "api/DB")["action"], "ok");
    assert_eq!(item(&r, "app1/DB")["action"], "ok");
    let sent = writes(&live);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].1,
        serde_json::json!({"secrets": {"DB": {"name": "DB", "type": "secret_text", "text": "s3cr3t-new"}}})
    );
    assert_eq!(
        sent[1].1,
        serde_json::json!({"values": {"DB": "s3cr3t-new"}})
    );
    assert_eq!(fly_log(bin.path()), ["secrets deploy -a app1"]);
    let store = w.home.path().join(".config/envvars/app");
    assert_eq!(
        fs::read_to_string(&store).unwrap(),
        "export DB='s3cr3t-new' # the db\nKEY=s3cr3t-key\n"
    );
    let r = w.run(&live, &["plan", "--target", "fly"], &env, 0);
    assert_eq!(item(&r, "app1/DB")["action"], "ok");

    // The same value again, an empty one, and no way to ask: nothing is written.
    let why = |r: &Value| r["error"]["message"].as_str().unwrap().to_string();
    let r = w.feed(&live, &args, &env, "s3cr3t-new\n", 3);
    assert!(why(&r).contains("already has"), "{r}");
    let r = w.feed(&live, &args, &env, "\n", 3);
    assert!(why(&r).contains("is empty"), "{r}");
    let r = w.run(&live, &["rotate", "DB", "--yes"], &env, 3);
    assert!(why(&r).contains("--stdin"), "{r}");
    // A pasted value is not repeated; no name lists what there is.
    let r = w.run(&live, &["rotate", "DB", "s3cr3t-pem"], &env, 3);
    assert!(why(&r).contains("number 2"), "{r}");
    let r = w.run(&live, &["rotate"], &env, 3);
    assert!(why(&r).contains("DB, STRIPE"), "{r}");
    let r = w.run(&live, &args, &[("CLAUDECODE", "1")], 2);
    assert_eq!(r["human_steps"][0]["id"], "owner-only");
    assert_eq!(writes(&live).len(), 2);
}

#[test]
fn rotate_makes_a_generated_value_and_apply_finishes_after_a_failure() {
    let w = World::new(
        "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\n\
         secrets = [{ name = \"DB\", generate = \"hex\" }]\n",
    );
    let down = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 400, "{}")]);
    let r = w.run(&down, &["rotate", "DB", "--yes"], &[], 1);
    assert_eq!(item(&r, "api/DB")["action"], "drift");
    let store = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
    assert!(!store.contains("s3cr3t-db"), "the old value is gone");
    let up = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    w.run(&up, &["apply", "--yes"], &[], 0);
    let sent = writes(&up)[0].1["secrets"]["DB"]["text"].clone();
    let sent = sent.as_str().unwrap();
    assert_eq!(sent.len(), 64);
    assert!(
        store.contains(&format!("export DB='{sent}'\n")),
        "same value"
    );
    // A place that cannot be read stops it before the store changes.
    let no = api(&[(W_LIST, 403, "{}")]);
    w.run(&no, &["rotate", "DB", "--yes"], &[], 1);
    no.assert_only_get();
    let after = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
    assert_eq!(after, store);
}

#[test]
fn rotate_replaces_an_access_key_and_revokes_the_old_one_last() {
    let pages = "[[target]]\ntype = \"cloudflare-pages\"\nproject = \"web\"\nsecrets = [\"UP_ACCESS_KEY_ID\"]\n";
    let listed = r#"{"success":true,"result":[{"name":"UP_ACCESS_KEY_ID"},{"name":"UP_SECRET_ACCESS_KEY"}]}"#;
    let new = r#"{"success":true,"result":{"id":"tid2","value":"tok-3n-new"}}"#;
    let web = r#"{"success":true,"result":{"deployment_configs":{"production":{"env_vars":{"UP_ACCESS_KEY_ID":{"type":"secret_text"}}}}}}"#;
    const REVOKE: &str = "DELETE /user/tokens/tid";
    for (extra, revoked) in [("", true), (pages, false)] {
        let w = World::new(&format!("{KEYED}{extra}"));
        w.ee("UP_ACCESS_KEY_ID=tid\nUP_SECRET_ACCESS_KEY=s3cr3t-key\n");
        let live = api(&[
            (TOKENS, 200, ITS_TOKEN),
            ("GET /user/tokens/permission_groups", 200, GROUPS),
            ("POST /user/tokens", 200, new),
            (W_LIST, 200, listed),
            (W_BULK, 200, OK),
            ("GET /accounts/acc/pages/projects/web", 200, web),
            ("PATCH /accounts/acc/pages/projects/web", 200, OK),
            (REVOKE, 200, OK),
        ]);
        let r = w.run(&live, &["rotate", "UP", "--yes"], &[], 0);
        let sent = writes(&live);
        assert_eq!(sent[0].0, "POST /user/tokens");
        assert_eq!(sent[1].0, W_BULK);
        assert_eq!(sent[1].1["secrets"]["UP_ACCESS_KEY_ID"]["text"], "tid2");
        assert_eq!(sent.last().unwrap().0 == REVOKE, revoked, "{sent:?}");
        // Pages runs with the old key until its next deployment.
        let steps = r["human_steps"].to_string();
        assert_eq!(steps.contains("still works"), !revoked, "{steps}");
        let store = fs::read_to_string(w.home.path().join(".config/envvars/app")).unwrap();
        assert!(store.contains("UP_ACCESS_KEY_ID='tid2'\n"), "{store}");
        assert!(!store.contains("s3cr3t-key"));
    }
}

const ENTRIES: &str = r#"{"success":true,"result":[],"result_info":{"page":1,"total_pages":1}}"#;

#[test]
fn import_reads_what_exists_and_writes_it_down_once() {
    let w = World::new(WORKER);
    let kv = r#"{"success":true,"result":[{"id":"i","title":"cache"}],"result_info":{"page":1,"total_pages":1}}"#;
    let pages = r#"{"success":true,"result":[{"name":"web","production_branch":"main"}],"result_info":{"page":1,"total_pages":1}}"#;
    let web = r#"{"success":true,"result":{"name":"web","production_branch":"main","deployment_configs":{"production":{"env_vars":{"TOKEN":{"type":"secret_text"},"MODE":{"type":"plain_text","value":"s3cr3t-pem"}}}}}}"#;
    let live = api(&[
        ("GET /repos/acme/x", 200, PUBLIC),
        (
            G_LIST,
            200,
            r#"{"secrets":[{"name":"NPM","updated_at":"t"},{"name":"CLOUDFLARE_API_TOKEN","updated_at":"t"}]}"#,
        ),
        (
            "GET /repos/acme/x/environments",
            200,
            r#"{"environments":[{"name":"prod"}]}"#,
        ),
        (
            E_LIST,
            200,
            r#"{"secrets":[{"name":"KEY","updated_at":"t"}]}"#,
        ),
        (
            "GET /accounts/acc/r2/buckets",
            200,
            r#"{"success":true,"result":{"buckets":[{"name":"uploads"}]}}"#,
        ),
        ("GET /accounts/acc/storage/kv/namespaces", 200, kv),
        ("GET /accounts/acc/d1/database", 200, ENTRIES),
        ("GET /accounts/acc/queues", 403, "{}"),
        ("GET /accounts/acc/pages/projects", 200, pages),
        ("GET /accounts/acc/pages/projects/web", 200, web),
        (
            "GET /accounts/acc/workers/scripts",
            200,
            r#"{"success":true,"result":[{"id":"api"}]}"#,
        ),
        (W_LIST, 200, W_BOTH),
        (
            "GET /apps",
            200,
            r#"{"total_apps":1,"apps":[{"name":"app1"}]}"#,
        ),
        (
            "GET /apps/app1",
            200,
            r#"{"name":"app1","organization":{"slug":"acme"}}"#,
        ),
        (F_LIST, 200, F_DB),
        ("GET /accounts/acc/r2/buckets/uploads", 200, BUCKET),
    ]);
    let before = fs::read_to_string(w.repo.path().join("sync.toml")).unwrap();
    let r = w.run(&live, &["import"], &[], 1);
    for key in ["uploads", "cache", "web", "app1", "acme/x/NPM", "api/OTHER"] {
        assert_eq!(item(&r, key)["action"], "drift", "{key}");
    }
    assert_eq!(item(&r, "queues")["action"], "unknown");
    let all = r.to_string();
    assert!(!all.contains("MODE"));
    let file = || fs::read_to_string(w.repo.path().join("sync.toml")).unwrap();
    assert_eq!(file(), before, "only --write writes");

    // It names no value, so an agent may do it.
    w.run(&live, &["import", "--write"], &[("CLAUDECODE", "1")], 0);
    let text = file();
    assert!(text.starts_with(&before[..before.len() - 4]), "{text}");
    assert!(text.contains("key = \"KEY\" }, \"OTHER\"]"), "{text}");
    // hoist's other commands write it, so it is noted and never rotated here.
    let own = "{ name = \"CLOUDFLARE_API_TOKEN\", managed_by = \"hoist apply\" }";
    assert!(text.contains(own), "{text}");
    assert!(text.contains("type = \"fly-app\"\nname = \"app1\"\norg = \"acme\"\n"));
    assert!(text.contains(
        "environment = \"prod\"\nsecrets = [{ name = \"KEY\", key = \"KEY__ACME_X_PROD\" }]\n"
    ));
    w.run(&live, &["import"], &[], 0);
    assert_eq!(file(), text);

    // Known now, and left alone: the store has no value for `NPM`.
    let r = w.run(&live, &["plan"], &[], 0);
    assert_eq!(item(&r, "uploads")["action"], "ok");
    assert_eq!(item(&r, "acme/x/NPM")["action"], "unknown");
    assert!(reason(&r, "acme/x/NPM").contains("hoist sync rotate NPM"));
    live.assert_only_get();
}

#[test]
fn import_starts_a_file_with_an_empty_store_that_rotate_can_fill() {
    let w = World::new(WORKER);
    fs::remove_file(w.repo.path().join("sync.toml")).unwrap();
    let scripts = r#"{"success":true,"result":[{"id":"api"}]}"#;
    let live = api(&[
        ("GET /accounts/acc/workers/scripts", 200, scripts),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    let only = ["import", "--write", "--target", "cloudflare-worker"];
    w.run(&live, &only, &[], 0);
    let r = w.run(&live, &["check"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "unknown");
    w.run(&live, &["apply", "--yes"], &[], 0);
    live.assert_only_get();
    let args = ["rotate", "DB", "--stdin", "--yes"];
    w.feed(&live, &args, &[], "s3cr3t-new", 0);
    assert_eq!(writes(&live).len(), 1);
    let r = w.run(&live, &["plan"], &[], 0);
    assert_eq!(item(&r, "api/DB")["action"], "ok");
}

#[test]
fn import_never_gives_two_places_one_value() {
    // `DB` is at three places and `KEY` is a key of the file: nobody knows if the values differ.
    let w = World::new(
        "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = [\"DB\", { name = \"STRIPE\", key = \"KEY\" }]\n",
    );
    let all = r#"{"secrets":[{"name":"DB","digest":"d"},{"name":"KEY","digest":"k"},{"name":"SAME","digest":"s"}]}"#;
    let app = |n: &str| format!(r#"{{"name":"{n}","organization":{{"slug":"acme"}}}}"#);
    let (one, two) = (app("app-1"), app("app-2"));
    let live = api(&[
        (
            "GET /apps",
            200,
            r#"{"apps":[{"name":"app-1"},{"name":"app-2"}]}"#,
        ),
        ("GET /apps/app-1", 200, &one),
        ("GET /apps/app-2", 200, &two),
        ("GET /apps/app-1/secrets", 200, all),
        ("GET /apps/app-2/secrets", 200, all),
        ("POST /apps/app-2/secrets", 200, r#"{"version":2}"#),
    ]);
    let args = ["import", "--write", "--target", "fly"];
    w.run(&live, &args, &[], 0);
    let text = fs::read_to_string(w.repo.path().join("sync.toml")).unwrap();
    for name in ["DB", "KEY", "SAME"] {
        for at in ["APP_1", "APP_2"] {
            let want = format!("{{ name = \"{name}\", key = \"{name}__{at}\" }}");
            assert!(text.contains(&want), "{want} in {text}");
        }
    }
    let r = w.run(&live, &["rotate", "SAME", "--yes"], &[], 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("ee/SAME__APP_1, ee/SAME__APP_2"), "{why}");
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let args = ["rotate", "SAME__APP_2", "--stdin", "--yes"];
    w.feed(&live, &args, &env, "s3cr3t-new", 0);
    let sent = writes(&live);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "POST /apps/app-2/secrets");
}

#[test]
fn rotate_sends_nothing_when_the_store_did_not_keep_the_value() {
    let store = "[stores.c]\ntype = \"command\"\ncommand = [\"echo\", \"old-{key}\"]\nwrite = [\"true\", \"{key}\"]\n";
    let with = |body: &str| {
        let w = World::new(body);
        let path = w.repo.path().join("sync.toml");
        let text = fs::read_to_string(&path).unwrap() + store;
        fs::write(path, text.replace("store = \"ee\"", "store = \"c\"")).unwrap();
        w
    };
    let live = api(&[
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
        (TOKENS, 200, ITS_TOKEN),
        ("GET /user/tokens/permission_groups", 200, GROUPS),
        (
            "POST /user/tokens",
            200,
            r#"{"success":true,"result":{"id":"tid2","value":"tok-3n-new"}}"#,
        ),
        ("DELETE /user/tokens/tid2", 200, OK),
        ("DELETE /user/tokens/tid", 200, OK),
    ]);
    let args = ["rotate", "DB", "--stdin", "--yes"];
    let r = with(WORKER).feed(&live, &args, &[], "s3cr3t-new", 1);
    assert!(reason(&r, "c/DB").contains("does not give back"), "{r}");
    live.assert_only_get();
    let r = with(KEYED).run(&live, &["rotate", "UP", "--yes"], &[], 1);
    assert!(
        reason(&r, "hoist:sync:acc:r2:uploads").contains("was revoked"),
        "{r}"
    );
    let sent: Vec<String> = writes(&live).into_iter().map(|(p, _)| p).collect();
    assert_eq!(sent, ["POST /user/tokens", "DELETE /user/tokens/tid2"]);
}

#[test]
fn rotate_names_an_old_access_key_it_did_not_revoke() {
    let new = r#"{"success":true,"result":{"id":"tid2","value":"tok-3n-new"}}"#;
    let listed = r#"{"success":true,"result":[{"name":"UP_ACCESS_KEY_ID"},{"name":"UP_SECRET_ACCESS_KEY"}]}"#;
    let live = api(&[
        (W_LIST, 200, listed),
        (W_BULK, 200, OK),
        (TOKENS, 200, NO_TOKENS),
        (TOKENS, 200, ITS_TOKEN),
        ("GET /user/tokens/permission_groups", 200, GROUPS),
        ("POST /user/tokens", 200, new),
    ]);
    // Made by hand: its token does not have hoist's name.
    let w = World::new(KEYED);
    w.ee("UP_ACCESS_KEY_ID=byhand\nUP_SECRET_ACCESS_KEY=s3cr3t-key\n");
    let r = w.run(&live, &["rotate", "UP", "--yes"], &[], 0);
    let steps = r["human_steps"].to_string();
    assert!(steps.contains("hoist leaves it"), "{steps}");
    assert!(!steps.contains("byhand"));
    // The next secret fails after the key was replaced: nothing was sent, the old key stays.
    let w = World::new(&format!(
        "[stores.c]\ntype = \"command\"\ncommand = [\"true\", \"{{key}}\"]\nwrite = [\"false\", \"{{key}}\"]\n\
         {KEYED}[[target]]\ntype = \"fly\"\napp = \"app1\"\nsecrets = [{{ name = \"DB\", store = \"c\", generate = \"hex\" }}]\n"
    ));
    w.ee("UP_ACCESS_KEY_ID=tid\nUP_SECRET_ACCESS_KEY=s3cr3t-key\n");
    let live = api(&[
        (W_LIST, 200, listed),
        (F_LIST, 200, F_DB),
        (TOKENS, 200, ITS_TOKEN),
        ("GET /user/tokens/permission_groups", 200, GROUPS),
        ("POST /user/tokens", 200, new),
    ]);
    let bin = tempfile::tempdir().unwrap();
    let fly = stub(bin.path(), "fly", "exit 0");
    let env = [("HOIST_FLY", fly.to_str().unwrap())];
    let r = w.run(&live, &["rotate", "UP", "DB", "--yes"], &env, 1);
    assert!(r["human_steps"].to_string().contains("still works"), "{r}");
    assert_eq!(writes(&live).len(), 1);
}

#[test]
fn an_ignored_env_file_that_links_to_a_tracked_one_is_refused() {
    let w = with_store("type = \"dotenv\"\nfile = \".env\"\n", "DB");
    let dir = w.repo.path();
    fs::write(dir.join(".gitignore"), ".env\n").unwrap();
    fs::write(dir.join("shared.txt"), "DB=s3cr3t-db\n").unwrap();
    std::os::unix::fs::symlink("shared.txt", dir.join(".env")).unwrap();
    assert!(refused(&w, &[]).contains("shared.txt is not ignored by git"));
    let none = api(&[]);
    w.feed(
        &none,
        &["rotate", "DB", "--stdin", "--yes"],
        &[],
        "s3cr3t-new",
        3,
    );
    let kept = fs::read_to_string(dir.join("shared.txt")).unwrap();
    assert_eq!(kept, "DB=s3cr3t-db\n");
}

/// A repo `acme/x` that holds all projects: `projects/<name>/sync.toml`.
fn central(files: &[(&str, &str)]) -> World {
    let w = World::new("");
    fs::remove_file(w.repo.path().join("sync.toml")).unwrap();
    for (name, body) in files {
        let dir = w.repo.path().join("projects").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("sync.toml"), format!("version = 1\n{body}")).unwrap();
    }
    w
}

const STORE: &str = "store = \"ee\"\n[stores.ee]\ntype = \"ee\"\nfile = \"app\"\n";

/// `repo`, then the store, then `body`.
fn project(repo: &str, body: &str) -> String {
    format!("repo = \"{repo}\"\n{STORE}{body}")
}

fn list(entries: &str) -> String {
    format!(r#"{{"success":true,"result":[{entries}],"result_info":{{"page":1,"total_pages":1}}}}"#)
}

#[test]
fn a_project_file_names_its_own_repo_and_origin_is_never_used() {
    let target = "[[target]]\ntype = \"github\"\nsecrets = [\"KEY\"]\n";
    let w = central(&[
        ("shop", &project("acme/shop", target)),
        ("blog", &format!("{STORE}{target}")),
    ]);
    let live = api(&[
        ("GET /repos/acme/shop", 200, PUBLIC),
        (
            "GET /repos/acme/shop/actions/secrets",
            200,
            r#"{"secrets":[]}"#,
        ),
    ]);
    let r = w.run(
        &live,
        &["plan", "--file", "projects/shop/sync.toml"],
        &[],
        0,
    );
    assert_eq!(item(&r, "acme/shop/KEY")["action"], "create");
    let r = w.run(
        &live,
        &["apply", "--file", "projects/blog/sync.toml"],
        &[],
        3,
    );
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("add `repo = \"owner/name\"`"), "{why}");
    live.assert_only_get();
    // However the file is named.
    let blog = w.repo.path().join("projects/blog");
    fs::copy(blog.join("sync.toml"), blog.join("prod.toml")).unwrap();
    fs::create_dir(blog.join("more")).unwrap();
    fs::copy(blog.join("sync.toml"), blog.join("more/sync.toml")).unwrap();
    std::os::unix::fs::symlink(&blog, w.repo.path().join("b")).unwrap();
    std::os::unix::fs::symlink(blog.join("sync.toml"), w.repo.path().join("c.toml")).unwrap();
    // Links that lead out of the folder.
    let infra = w.repo.path().join("infra/blog");
    fs::create_dir_all(&infra).unwrap();
    fs::copy(blog.join("sync.toml"), infra.join("sync.toml")).unwrap();
    std::os::unix::fs::symlink(&infra, w.repo.path().join("projects/out")).unwrap();
    fs::create_dir(w.repo.path().join("other")).unwrap();
    let all = w.repo.path().join("other/projects");
    std::os::unix::fs::symlink(w.repo.path().join("infra"), all).unwrap();
    for file in [
        "projects/shop/../blog/sync.toml",
        "projects/blog/prod.toml",
        "projects/blog/more/sync.toml",
        "b/sync.toml",
        "c.toml",
        "projects/out/sync.toml",
        "other/projects/blog/sync.toml",
    ] {
        let r = w.run(&live, &["plan", "--file", file], &[], 3);
        let why = r["error"]["message"].as_str().unwrap();
        assert!(why.contains("add `repo = \"owner/name\"`"), "{file}: {why}");
    }
    // The same from inside the folder.
    let mut c = hoist();
    c.current_dir(w.repo.path().join("projects/blog"))
        .env("HOME", w.home.path())
        .args(["sync", "plan"])
        .assert()
        .code(3);
}

/// Two KV namespaces and two Workers of two projects, one of them with a Worker without secrets.
fn two_projects() -> Vec<(&'static str, u16, String)> {
    vec![
        (
            "GET /accounts/acc/storage/kv/namespaces",
            200,
            list(
                r#"{"id":"1","title":"Shop-cache"},{"id":"2","title":"blog-cache"},{"id":"3","title":"shop-old"}"#,
            ),
        ),
        (
            "GET /accounts/acc/workers/scripts",
            200,
            list(r#"{"id":"shop-api"},{"id":"shop-cron"},{"id":"blog"}"#),
        ),
        (
            "GET /accounts/acc/workers/scripts/shop-api/secrets",
            200,
            list(r#"{"name":"AI"},{"name":"DB"}"#),
        ),
        (
            "GET /accounts/acc/workers/scripts/shop-cron/secrets",
            200,
            list(""),
        ),
        ("GET /repos/acme/shop", 200, PUBLIC.into()),
        (
            "GET /repos/acme/shop/actions/secrets",
            200,
            r#"{"secrets":[{"name":"NPM","updated_at":"2026-01-02T03:04:05Z"}]}"#.into(),
        ),
        (
            "GET /repos/acme/shop/environments",
            200,
            r#"{"environments":[]}"#.into(),
        ),
    ]
}

fn api_of(routes: &[(&'static str, u16, String)]) -> FakeApi {
    let all: Vec<_> = routes
        .iter()
        .map(|(k, s, b)| (*k, *s, b.as_str()))
        .collect();
    api(&all)
}

#[test]
fn import_into_a_project_takes_only_its_own_names_and_leaves_what_others_have() {
    let shared = format!(
        "{STORE}[[resource]]\ntype = \"cloudflare-kv\"\nname = \"shop-old\"\n[[target]]\ntype = \
         \"cloudflare-worker\"\nworker = \"shop-api\"\nsecrets = [\"AI\"]\n"
    );
    let w = central(&[("shared", &shared)]);
    let live = api_of(&two_projects());
    let file = "projects/shop/sync.toml";
    let args = ["import", "--file", file, "--repo", "acme/shop", "--write"];
    w.run(&live, &args, &[], 0);
    live.assert_only_get();
    let text = fs::read_to_string(w.repo.path().join(file)).unwrap();
    assert!(text.contains("version = 1\nrepo = \"acme/shop\"\nstore = \"main\"\n"));
    assert!(text.contains("name = \"Shop-cache\""), "{text}");
    assert!(
        text.contains("worker = \"shop-api\"\nsecrets = [\"DB\"]"),
        "{text}"
    );
    assert!(
        text.contains("worker = \"shop-cron\"\nsecrets = []"),
        "{text}"
    );
    assert!(
        text.contains("repo = \"acme/shop\"\nsecrets = [\"NPM\"]"),
        "{text}"
    );
    for other in ["blog", "shop-old", "\"AI\"", "acme/x"] {
        assert!(!text.contains(other), "{other} in {text}");
    }
    // Nothing more to add, and another name needs --match.
    w.run(&live, &["import", "--file", file], &[], 0);
    let r = w.run(
        &live,
        &["import", "--file", file, "--match", "BLOG"],
        &[],
        1,
    );
    assert_eq!(item(&r, "blog-cache")["action"], "drift");
    // The same through another way to write the path, also for a folder that does not exist yet.
    fs::remove_file(w.repo.path().join(file)).unwrap();
    for file in [
        "projects/shared/../shop/sync.toml",
        "projects/no/../shop/sync.toml",
    ] {
        let r = w.run(&live, &["import", "--file", file], &[], 1);
        assert_eq!(item(&r, "Shop-cache")["action"], "drift");
        let all = r.to_string();
        for other in ["blog-cache", "shop-old", "shop-api/AI"] {
            assert!(!all.contains(&format!("\"{other}\"")), "{other} in {all}");
        }
    }
    let args = ["import", "--file", file, "--repo", "acme/shop", "--write"];
    w.run(&live, &args, &[], 0);
    // A repo is set once.
    let args = ["import", "--file", file, "--repo", "acme/other"];
    w.run(&live, &args, &[], 3);
}

#[test]
fn a_project_without_anything_gets_a_file_that_holds_its_repo() {
    let w = central(&[]);
    let live = api_of(&two_projects());
    let file = "projects/empty/sync.toml";
    let args = ["import", "--file", file, "--write", "--target", "fly/none"];
    w.run(&live, &args, &[], 0);
    assert!(!w.repo.path().join(file).exists(), "nothing to write");
    let args = [&args[..], &["--repo", "acme/empty"]].concat();
    w.run(&live, &args, &[], 0);
    let r = w.run(&live, &["plan", "--file", file], &[], 0);
    assert_eq!(r["items"].as_array().unwrap().len(), 0);
}

#[test]
fn the_overview_says_what_each_project_has_and_what_none_has() {
    let shop = project(
        "acme/shop",
        "[[resource]]\ntype = \"cloudflare-kv\"\nname = \"Shop-cache\"\n\
         [[resource]]\ntype = \"cloudflare-d1\"\nname = \"shop-db\"\n\
         [[target]]\ntype = \"cloudflare-worker\"\nworker = \"shop-api\"\nsecrets = [\"DB\", \"GONE\"]\n\
         [[target]]\ntype = \"cloudflare-pages\"\nproject = \"web\"\nsecrets = [\"TOKEN\"]\n",
    );
    let shared = format!(
        "{STORE}[[target]]\ntype = \"cloudflare-worker\"\nworker = \"shop-api\"\nsecrets = [\"AI\"]\n"
    );
    let old = format!(
        "status = \"retired\"\n{}",
        project(
            "acme/old",
            "[[resource]]\ntype = \"cloudflare-kv\"\nname = \"shop-old\"\n\
             [[resource]]\ntype = \"cloudflare-kv\"\nname = \"long-gone\"\n"
        )
    );
    let blog = project(
        "acme/blog",
        "[[target]]\ntype = \"fly\"\napp = \"blog-api\"\nsecrets = [{ name = \"MY_DB\", key = \"DB\" }]\n",
    );
    let w = central(&[
        ("a-shared", &shared),
        ("blog", &blog),
        ("old", &old),
        ("shop", &shop),
    ]);
    let mut routes = two_projects();
    let web = r#"{"name":"web","production_branch":"main","domains":["web.pages.dev","www.shop.dev"],"deployment_configs":{"production":{"env_vars":{"TOKEN":{"type":"secret_text"},"MODE":{"type":"plain_text","value":"s3cr3t-pem"}}},"preview":{}}}"#;
    let odd = r#"{"name":"o|d`d","production_branch":"main","deployment_configs":{"production":{},"preview":{}}}"#;
    routes.extend([
        ("GET /accounts/acc/d1/database", 200, list("")),
        ("GET /accounts/acc/queues", 403, "{}".into()),
        (
            "GET /accounts/acc/r2/buckets",
            200,
            r#"{"success":true,"result":{"buckets":[]}}"#.into(),
        ),
        (
            "GET /accounts/acc/pages/projects",
            200,
            list(&format!("{web},{odd}")),
        ),
        (
            "GET /accounts/acc/workers/scripts/blog/secrets",
            200,
            list(r#"{"name":"LOST"}"#),
        ),
        (
            "GET /zones",
            200,
            list(r#"{"name":"shop.dev"},{"name":"idle.dev"}"#),
        ),
        (
            "GET /accounts/acc/workers/domains",
            200,
            list(r#"{"hostname":"blog.shop.dev","service":"blog"}"#),
        ),
        ("GET /apps", 200, r#"{"apps":[{"name":"blog-api"}]}"#.into()),
        (
            "GET /apps/blog-api",
            200,
            r#"{"name":"blog-api","organization":{"slug":"personal"}}"#.into(),
        ),
        (
            "GET /apps/blog-api/secrets",
            200,
            r#"{"secrets":[{"name":"MY_DB","digest":"d"}]}"#.into(),
        ),
    ]);
    let live = api_of(&routes);
    let args = ["overview", "--write"];
    let agent = [("CLAUDECODE", "1"), ("HOIST_NOW", "2026-12-28T10:00:00Z")];
    let r = w.run(&live, &args, &agent, 1);
    live.assert_only_get();
    let is = |key: &str, action: &str, why: &str| {
        assert_eq!(item(&r, key)["action"], action, "{key}: {r}");
        assert!(reason(&r, key).contains(why), "{key}: {}", reason(&r, key));
    };
    is("Shop-cache", "ok", "project shop");
    is("blog-cache", "drift", "no project has it");
    is("shop-old", "drift", "old is retired");
    is("long-gone", "ok", "gone");
    is("shop-db", "drift", "does not exist");
    is("shop-api", "ok", "project shop");
    is("shop-cron", "drift", "no project has it");
    is("shop-api/AI", "ok", "project a-shared");
    is("shop-api/GONE", "drift", "not there");
    is("acme/shop/NPM", "drift", "no sync.toml lists it");
    is("blog-api", "ok", "project blog");
    // The same store file and key in two projects: one `rotate` would leave the other behind.
    is("DB", "drift", "blog and shop send the same value");
    is("queues", "unknown", "cannot be read");
    is("web:production/TOKEN", "ok", "project shop");

    let page = fs::read_to_string(w.repo.path().join("INVENTORY.md")).unwrap();
    for line in [
        "Made by `hoist sync overview --write` on 2026-12-28",
        "**Not complete.**",
        "| `shop` | active | `acme/shop` | D1 database: `shop-db`; KV namespace: `Shop-cache`; Pages project: `web`; Worker: `shop-api` | `www.shop.dev` | 3 | 4 |",
        "| `old` | retired | `acme/old` |",
        "- `old`: retired, but KV namespace `shop-old` still exists",
        "| Pages project | `o\\|d'd` |",
        "| Worker | `blog` | `blog.shop.dev` | `LOST` |",
        "| `AI` | `a-shared` | `cloudflare-worker/shop-api` (project `shop`) |",
        "| `idle.dev` | – |",
        "| `shop.dev` | `cloudflare-worker/blog` (no project), `shop` |",
    ] {
        assert!(page.contains(line), "{line} in {page}");
    }
    for never in ["MODE", "acme/old environments", "(project `a-shared`)"] {
        assert!(!page.contains(never), "{never} in {page}");
    }
}

#[test]
fn an_overview_that_could_read_nothing_claims_nothing() {
    let w = central(&[(
        "shop",
        &project(
            "acme/shop",
            "[[resource]]\ntype = \"cloudflare-kv\"\nname = \"c\"\n[[target]]\ntype = \"github\"\nenvironment = \"prod\"\nsecrets = [\"KEY\"]\n",
        ),
    )]);
    let live = api(&[("GET /user", 500, "{}")]);
    let r = w.run(&live, &["overview"], &[], 0);
    let all = r["items"].as_array().unwrap();
    assert!(all.iter().all(|i| i["action"] == "unknown"), "{r}");
    assert!(!w.repo.path().join("INVENTORY.md").exists());
    let bare = World::new(WORKER);
    bare.run(&live, &["overview"], &[], 3);
}

#[test]
fn a_checkout_in_a_folder_called_projects_is_its_own_repo() {
    let home = tempfile::tempdir().unwrap();
    let app = home.path().join("projects/app");
    fs::create_dir_all(&app).unwrap();
    git(&app, &["init", "-q"]);
    let url = "https://github.com/acme/app.git";
    git(&app, &["remote", "add", "origin", url]);
    let target = "[[target]]\ntype = \"github\"\nsecrets = [\"KEY\"]\n";
    let w = World::new(target);
    fs::copy(w.repo.path().join("sync.toml"), app.join("sync.toml")).unwrap();
    let live = api(&[
        ("GET /repos/acme/app", 200, PUBLIC),
        (
            "GET /repos/acme/app/actions/secrets",
            200,
            r#"{"secrets":[]}"#,
        ),
    ]);
    let file = app.join("sync.toml");
    let r = w.run(&live, &["plan", "--file", file.to_str().unwrap()], &[], 0);
    assert_eq!(item(&r, "acme/app/KEY")["action"], "create");
    // Also when a link in such a folder leads to it.
    fs::create_dir(w.repo.path().join("projects")).unwrap();
    std::os::unix::fs::symlink(&app, w.repo.path().join("projects/app")).unwrap();
    let args = ["plan", "--file", "projects/app/sync.toml"];
    let r = w.run(&live, &args, &[], 0);
    assert_eq!(item(&r, "acme/app/KEY")["action"], "create");
}

#[test]
fn a_fly_app_of_an_organization_that_cannot_be_listed_is_not_called_missing() {
    let target =
        |n: &str| format!("[[target]]\ntype = \"fly\"\napp = \"{n}\"\nsecrets = [\"DB\"]\n");
    let app = |n: &str, org: &str| {
        format!("[[resource]]\ntype = \"fly-app\"\nname = \"{n}\"\norg = \"{org}\"\n")
    };
    let body = [
        app("a1", "shut"),
        app("a2", "open"),
        target("a1"),
        target("a3"),
    ]
    .concat();
    let w = central(&[("shop", &project("acme/shop", &body))]);
    for status in [403, 404, 500] {
        // Every `/apps/<app>` is a 404.
        let live = api(&[
            ("GET /apps?org_slug=shut", status, "{}"),
            ("GET /apps?org_slug=open", 200, r#"{"apps":[]}"#),
        ]);
        let r = w.run(&live, &["overview"], &[], 1);
        let of = |key: &str| -> Vec<&str> {
            let all = r["items"].as_array().unwrap().iter();
            all.filter(|i| i["key"] == key)
                .map(|i| i["action"].as_str().unwrap())
                .collect()
        };
        assert_eq!(of("a1"), ["unknown", "unknown"], "{status}: {r}");
        assert_eq!(of("a2"), ["drift"], "{status}: {r}");
        assert_eq!(of("a3"), ["unknown"], "{status}: {r}");
    }
}

#[test]
fn the_overview_finds_a_fly_app_in_an_organization_no_file_names() {
    let app = |n: &str| format!("[[target]]\ntype = \"fly\"\napp = \"{n}\"\nsecrets = [\"DB\"]\n");
    let named = "[[resource]]\ntype = \"fly-app\"\nname = \"a1\"\norg = \"home\"\n";
    let body = [app("a2"), app("a3"), app("a4"), named.to_string()].concat();
    let w = central(&[("shop", &project("acme/shop", &body))]);
    let secrets = r#"{"secrets":[{"name":"DB","digest":"d"}]}"#;
    let live = api(&[
        ("GET /apps", 200, r#"{"apps":[]}"#),
        (
            "GET /apps/a1",
            200,
            r#"{"name":"a1","organization":{"slug":"home"}}"#,
        ),
        ("GET /apps/a1/secrets", 200, r#"{"secrets":[]}"#),
        (
            "GET /apps/a2",
            200,
            r#"{"name":"a2","organization":{"slug":"acme"}}"#,
        ),
        ("GET /apps/a2/secrets", 200, secrets),
        ("GET /apps/a3", 403, "{}"),
    ]);
    // --fly-org adds an organization; it does not leave out the one of `a1`.
    let r = w.run(&live, &["overview", "--fly-org", "acme"], &[], 1);
    let orgs = |o: &str| {
        let url = format!("/apps?org_slug={o}");
        live.requests().iter().any(|q| q.url.starts_with(&url))
    };
    assert!(orgs("acme") && orgs("home"));
    assert_eq!(item(&r, "a1")["action"], "ok");
    assert_eq!(item(&r, "a2/DB")["action"], "ok");
    let of = |key: &str| -> Vec<&str> {
        let all = r["items"].as_array().unwrap().iter();
        all.filter(|i| i["key"] == key)
            .map(|i| i["action"].as_str().unwrap())
            .collect()
    };
    assert_eq!(of("a3"), ["unknown"], "{r}");
    assert_eq!(of("app/a3"), ["unknown"], "{r}");
    assert_eq!(of("a4"), ["drift"], "{r}");
}

#[test]
fn the_overview_keeps_the_owner_of_what_it_could_not_read_and_of_the_other_environment() {
    let body = "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"shop-api\"\nsecrets = [\"DB\"]\n\
                [[target]]\ntype = \"cloudflare-pages\"\nproject = \"web\"\nsecrets = [\"TOKEN\"]\n\
                [[target]]\ntype = \"github\"\nrepo = \"acme/infra\"\nenvironment = \"prod\"\nsecrets = [\"KEY\"]\n";
    let w = central(&[("shop", &project("acme/shop", body))]);
    let web = list(
        r#"{"name":"web","deployment_configs":{"production":{"env_vars":{"TOKEN":{"type":"secret_text"}}},"preview":{"env_vars":{"EXTRA":{"type":"secret_text"}}}}}"#,
    );
    let (scripts, zones) = (list(r#"{"id":"shop-api"}"#), list(r#"{"name":"shop.dev"}"#));
    let hosts = list(r#"{"hostname":"api.shop.dev","service":"shop-api"}"#);
    let live = api(&[
        ("GET /accounts/acc/pages/projects", 200, &web),
        ("GET /accounts/acc/workers/scripts", 200, &scripts),
        (W_LIST_SHOP, 403, "{}"),
        ("GET /zones", 200, &zones),
        ("GET /accounts/acc/workers/domains", 200, &hosts),
        (
            "GET /repos/acme/infra/actions/secrets",
            200,
            r#"{"secrets":[{"name":"LOOSE","updated_at":"2026-01-02T03:04:05Z"}]}"#,
        ),
    ]);
    let r = w.run(&live, &["overview", "--write"], &[], 1);
    assert_eq!(item(&r, "web:preview/EXTRA")["action"], "drift");
    assert_eq!(item(&r, "acme/infra/LOOSE")["action"], "drift");
    assert_eq!(item(&r, "shop-api")["action"], "unknown");
    let page = fs::read_to_string(w.repo.path().join("INVENTORY.md")).unwrap();
    assert!(page.contains("| `shop.dev` | `shop` |"), "{page}");
    assert!(
        page.contains("- `shop`: secret `EXTRA` at `cloudflare-pages/web:preview`"),
        "{page}"
    );
}

const W_LIST_SHOP: &str = "GET /accounts/acc/workers/scripts/shop-api/secrets";

const MANAGED: &str = "[[target]]\ntype = \"github\"\nenvironment = \"prod\"\n\
    secrets = [\"KEY\", { name = \"TAG\", managed_by = \"hoist apply\" }, { name = \"AI\", optional = true }]\n";

fn env_secrets(names: &[&str]) -> String {
    let all: Vec<String> = names
        .iter()
        .map(|n| format!(r#"{{"name":"{n}","updated_at":"2026-01-02T03:04:05Z"}}"#))
        .collect();
    format!(r#"{{"secrets":[{}]}}"#, all.join(","))
}

#[test]
fn a_managed_secret_is_only_looked_at_and_an_optional_one_may_be_missing() {
    let w = World::new(MANAGED);
    let (both, none, ai) = (
        env_secrets(&["KEY", "TAG"]),
        env_secrets(&["KEY"]),
        env_secrets(&["KEY", "TAG", "AI"]),
    );
    let start = |list: &str| api(&[("GET /repos/acme/x", 200, PUBLIC), (E_LIST, 200, list)]);
    let (tag, opt) = ("acme/x:prod/TAG", "acme/x:prod/AI");
    let r = w.run(&start(&both), &["plan"], &[], 0);
    assert_eq!(item(&r, tag)["action"], "ok");
    assert!(reason(&r, tag).contains("`hoist apply` manages it"));
    assert_eq!(item(&r, opt)["action"], "ok");
    assert!(reason(&r, opt).contains("hoist sync rotate AI"));
    // An agent reads no store, so it cannot say more.
    let r = w.run(&start(&both), &["check"], &[("CLAUDECODE", "1")], 0);
    assert_eq!(item(&r, tag)["action"], "ok");
    assert_eq!(item(&r, opt)["action"], "unknown");
    // Missing: said, and no reason to write it or to stop.
    let r = w.run(&start(&none), &["check"], &[], 1);
    assert_eq!(item(&r, tag)["action"], "drift");
    assert!(reason(&r, tag).contains("`hoist apply` puts it there"));
    // The optional one with a value is like any other.
    w.ee("KEY=s3cr3t-key\nAI=s3cr3t-new\n");
    let r = w.run(&start(&both), &["plan"], &[], 0);
    assert_eq!(item(&r, opt)["action"], "create");
    let r = w.run(&start(&ai), &["plan"], &[], 0);
    assert_eq!(item(&r, opt)["action"], "update");

    let live = start(&both);
    let r = w.feed(&live, &["rotate", "TAG", "--stdin", "--yes"], &[], "x", 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("`hoist apply` manages TAG"), "{why}");
    live.assert_only_get();
}

#[test]
fn a_missing_managed_secret_stops_no_other_write_and_prune_never_deletes_one() {
    let two = "[[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\n";
    let w = World::new(&format!(
        "{two}secrets = [\"DB\", {{ name = \"STRIPE\", key = \"KEY\" }}, {{ name = \"CERT\", managed_by = \"certbot\" }}]\n"
    ));
    let live = api(&[
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    let r = w.run(&live, &["apply", "--yes"], &[], 1);
    assert_eq!(item(&r, "api/DB")["action"], "ok");
    assert_eq!(item(&r, "api/CERT")["action"], "drift");
    assert_eq!(writes(&live).len(), 1);
    // hoist pushed it once; another tool has it now.
    w.toml(&format!(
        "{two}secrets = [\"DB\", {{ name = \"STRIPE\", managed_by = \"stripe-cli\" }}]\n"
    ));
    let both = api(&[(W_LIST, 200, W_BOTH), (W_BULK, 200, OK)]);
    let r = w.run(&both, &["apply", "--yes", "--prune"], &[], 0);
    assert!(reason(&r, "api/STRIPE").contains("`stripe-cli` manages it"));
    both.assert_only_get();
}

#[test]
fn a_place_with_only_managed_secrets_stops_no_other_write() {
    let text = "[[target]]\ntype = \"github\"\nenvironment = \"prod\"\n\
                secrets = [{ name = \"TAG\", managed_by = \"hoist apply\" }]\n\
                [[target]]\ntype = \"cloudflare-worker\"\nworker = \"api\"\nsecrets = [\"DB\"]\n";
    let free = r#"{"private":true,"owner":{"type":"Organization","plan":{"name":"free"}}}"#;
    let gone = r#"{"message":"Not Found"}"#;
    let db = r#"{"success":true,"result":[{"name":"DB"}]}"#;
    for (repo, env, action, exit) in [
        ((200, PUBLIC), 404, "drift", 1),
        ((200, free), 404, "drift", 1),
        ((200, PUBLIC), 403, "unknown", 0),
    ] {
        let w = World::new(text);
        let live = api(&[
            ("GET /repos/acme/x", repo.0, repo.1),
            (E_LIST, env, gone),
            (W_LIST, 200, W_NONE),
            (W_LIST, 200, db),
            (W_BULK, 200, OK),
        ]);
        let r = w.run(&live, &["apply", "--yes"], &[], exit);
        assert_eq!(item(&r, "acme/x:prod")["action"], action, "{r}");
        assert_eq!(item(&r, "api/DB")["action"], "ok");
        assert_eq!(writes(&live).len(), 1);
    }
}

#[test]
fn import_and_overview_show_the_credentials_of_hoists_other_commands() {
    let shop = project(
        "acme/shop",
        "[[target]]\ntype = \"github\"\nenvironment = \"release-tags\"\n\
         secrets = [{ name = \"RELEASE_TAG_KEY\", managed_by = \"hoist apply\" }, { name = \"AI\", optional = true }]\n",
    );
    let w = central(&[("shop", &shop)]);
    let envs = r#"{"environments":[{"name":"release-tags"},{"name":"prod"},{"name":"review"}]}"#;
    let (tags, prod, review) = (
        env_secrets(&["RELEASE_TAG_KEY"]),
        env_secrets(&[
            "SOPS_AGE_KEY",
            "CLOUDFLARE_API_TOKEN",
            "BOSUN_APP_KEY",
            "BOSUN_SIGNER_KEY",
            "ANTHROPIC_API_KEY",
        ]),
        env_secrets(&["ANTHROPIC_API_KEY"]),
    );
    let live = api(&[
        ("GET /repos/acme/shop", 200, PUBLIC),
        ("GET /repos/acme/shop/actions/secrets", 200, NONE_LISTED),
        ("GET /repos/acme/shop/environments", 200, envs),
        (
            "GET /repos/acme/shop/environments/release-tags/secrets",
            200,
            &tags,
        ),
        ("GET /repos/acme/shop/environments/prod/secrets", 200, &prod),
        (
            "GET /repos/acme/shop/environments/review/secrets",
            200,
            &review,
        ),
    ]);
    let r = w.run(&live, &["overview", "--write"], &[], 1);
    assert_eq!(
        item(&r, "acme/shop:release-tags/RELEASE_TAG_KEY")["action"],
        "ok"
    );
    assert_eq!(item(&r, "acme/shop:release-tags/AI")["action"], "ok");
    assert_eq!(item(&r, "acme/shop:prod/SOPS_AGE_KEY")["action"], "drift");
    let page = fs::read_to_string(w.repo.path().join("INVENTORY.md")).unwrap();
    let row = "| `RELEASE_TAG_KEY` | `shop` | `github/acme/shop:release-tags`, set 2026-01-02, by `hoist apply` |";
    assert!(page.contains(row), "{page}");

    let file = "projects/shop/sync.toml";
    let args = ["import", "--file", file, "--target", "github", "--write"];
    w.run(&live, &args, &[], 0);
    let text = fs::read_to_string(w.repo.path().join(file)).unwrap();
    for want in [
        "{ name = \"SOPS_AGE_KEY\", managed_by = \"hoist secrets grant\" }",
        "{ name = \"CLOUDFLARE_API_TOKEN\", managed_by = \"hoist apply\" }",
        "{ name = \"BOSUN_APP_KEY\", managed_by = \"hoist secrets set\" }",
        "{ name = \"BOSUN_SIGNER_KEY\", managed_by = \"hoist secrets set\" }",
        // Of the CI review in its environment, an app's own elsewhere.
        "secrets = [{ name = \"ANTHROPIC_API_KEY\", managed_by = \"hoist secrets set\" }]",
        "{ name = \"ANTHROPIC_API_KEY\", key = \"ANTHROPIC_API_KEY__",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    let r = w.run(&live, &["overview"], &[], 0);
    assert_eq!(item(&r, "acme/shop:prod/SOPS_AGE_KEY")["action"], "ok");
    live.assert_only_get();
}

const NONE_LISTED: &str = r#"{"secrets":[]}"#;

/// Cloudflare's CLI, signed in: it notes its arguments and hands out the token `tok-3n-run`.
const CF: &str = r#"
echo "$*" >> "$HOME/cf.log"
env | grep -E 'TOKEN|ACCOUNT_ID|API_KEY' | grep -v '^CLOUDFLARE_API_TOKEN=$' >> "$HOME/cf.env"
case "$3" in
permission-groups) echo '[{"id":"pr","name":"Pages Read","scopes":["com.cloudflare.api.account"]},
  {"id":"pw","name":"Pages Write","scopes":["com.cloudflare.api.account"]},
  {"id":"sr","name":"Workers Scripts Read","scopes":["com.cloudflare.api.account"]},
  {"id":"sw","name":"Workers Scripts Write","scopes":["com.cloudflare.api.account"]},
  {"id":"br","name":"Workers R2 Storage Bucket Item Read","scopes":["com.cloudflare.edge.r2.bucket"]},
  {"id":"bw","name":"Workers R2 Storage Bucket Item Write","scopes":["com.cloudflare.edge.r2.bucket"]}]' ;;
list) echo 'result_info: {}' >&2
  echo '[{"id":"tid","name":"hoist:sync:acc:r2:uploads"},
  {"id":"old1","name":"hoist sync (one run)","expires_on":"2020-01-01T00:00:00Z"},
  {"id":"now1","name":"hoist sync (one run)","expires_on":"2999-01-01T00:00:00Z"}]' ;;
create) case "$*" in
  *"one run"*) echo '{"id":"run1","value":"tok-3n-run"}' ;;
  *) echo '{"id":"tid2","value":"tok-3n-new"}' ;;
  esac ;;
delete) echo "{\"id\":\"$4\"}" ;;
esac"#;
const VERIFY: &str = "GET /user/tokens/verify";
const ACTIVE: &str = r#"{"success":true,"result":{"status":"active"}}"#;

/// `(PATH, …)` with `cf` on it, and no token in the environment.
fn signed_in(w: &World, script: &str) -> String {
    let bin = w.home.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    stub(&bin, "cf", script);
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())
}

fn log(w: &World, name: &str) -> Vec<String> {
    let text = fs::read_to_string(w.home.path().join(name)).unwrap_or_default();
    let _ = fs::remove_file(w.home.path().join(name));
    text.lines().map(str::to_string).collect()
}

/// Projects that share an account and permissions.
fn declared(files: &[(&str, &str)]) -> World {
    let w = central(files);
    let text = "account = \"acc\"\npermissions = [\"Workers Scripts Write\", \"Pages Write\"]\n";
    fs::write(w.repo.path().join("projects/cloudflare.toml"), text).unwrap();
    w
}

#[test]
fn with_declared_permissions_a_run_has_its_own_token_made_by_cf() {
    let w = declared(&[("x", &project("acme/x", WORKER))]);
    let path = signed_in(&w, CF);
    let envs = [
        ("PATH", path.as_str()),
        ("CLOUDFLARE_API_TOKEN", ""),
        ("CLOUDFLARE_ACCOUNT_ID", ""),
    ];
    const F: [&str; 2] = ["--file", "projects/x/sync.toml"];
    let live = api(&[
        (VERIFY, 200, ACTIVE),
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_NONE),
        (W_LIST, 200, W_BOTH),
        (W_BULK, 200, OK),
    ]);
    let r = w.run(&live, &["plan", F[0], F[1]], &envs, 0);
    assert_eq!(item(&r, "api/DB")["action"], "create");
    live.assert_only_get();
    let ran = log(&w, "cf.log");
    let what = |ran: &[String]| -> Vec<String> {
        let short = |l: &String| l.split(" --body").next().unwrap().to_string();
        ran.iter().map(short).collect()
    };
    let calls = [
        "user tokens permission-groups list",
        "user tokens list --per-page 50 --page 1 --include-expired",
        // Left by a run that was interrupted.
        "user tokens delete old1 --force",
        "user tokens create",
        "user tokens delete run1 --force",
    ];
    assert_eq!(what(&ran), calls);
    let body = |ran: &[String]| -> Value {
        serde_json::from_str(ran[3].split_once("--body ").unwrap().1).unwrap()
    };
    let made = body(&ran);
    assert!(made["expires_on"].is_string());
    assert_eq!(
        made["policies"],
        serde_json::json!([{
            "effect": "allow",
            "resources": {"com.cloudflare.api.account.acc": "*"},
            "permission_groups": [{"id": "pr"}, {"id": "sr"}],
        }]),
        "a plan only reads"
    );
    assert_eq!(log(&w, "cf.env"), [""; 0], "`cf` never sees hoist's tokens");
    let auth = |api: &FakeApi| {
        let all = api.requests();
        all.iter()
            .all(|q| q.auth.as_deref() == Some("Bearer tok-3n-run"))
    };
    assert!(auth(&live));

    w.run(&live, &["apply", "--yes", F[0], F[1]], &envs, 0);
    let ran = log(&w, "cf.log");
    assert_eq!(what(&ran), calls);
    assert_eq!(
        body(&ran)["policies"][0]["permission_groups"],
        serde_json::json!([{"id": "pw"}, {"id": "sw"}])
    );
    assert_eq!(writes(&live).len(), 1);
    assert!(auth(&live));

    // A token in the environment (CI) still wins, and hoist says so; an agent never signs in.
    let token = [envs[0], envs[2], ("CLOUDFLARE_API_TOKEN", "ci-tok")];
    w.run(&live, &["plan", F[0], F[1]], &token, 0);
    let r = w.run(
        &live,
        &["plan", F[0], F[1]],
        &[envs[0], envs[1], envs[2], ("CLAUDECODE", "1")],
        0,
    );
    assert!(reason(&r, "api").contains("agent session"), "{r}");
    assert_eq!(log(&w, "cf.log"), [""; 0]);
}

#[test]
fn an_access_key_is_made_and_revoked_through_cf() {
    let w = declared(&[("x", &project("acme/x", KEYED))]);
    w.ee("UP_ACCESS_KEY_ID=tid\nUP_SECRET_ACCESS_KEY=s3cr3t-key\n");
    let path = signed_in(&w, CF);
    let envs = [("PATH", path.as_str()), ("CLOUDFLARE_API_TOKEN", "")];
    let listed = r#"{"success":true,"result":[{"name":"UP_ACCESS_KEY_ID"},{"name":"UP_SECRET_ACCESS_KEY"}]}"#;
    let live = api(&[
        (VERIFY, 200, ACTIVE),
        (W_LIST, 200, listed),
        (W_BULK, 200, OK),
    ]);
    let args = ["rotate", "UP", "--yes", "--file", "projects/x/sync.toml"];
    w.run(&live, &args, &envs, 0);
    let ran = log(&w, "cf.log");
    let last: Vec<&str> = ran.iter().rev().take(2).map(String::as_str).collect();
    // The replaced key, then the token of the run.
    assert_eq!(
        last,
        [
            "user tokens delete run1 --force",
            "user tokens delete tid --force"
        ]
    );
    assert!(ran.iter().any(|l| l.contains("acc_default_uploads")));
    let sent = writes(&live);
    assert_eq!(sent.len(), 1, "no token call goes to the API directly");
    assert_eq!(sent[0].1["secrets"]["UP_ACCESS_KEY_ID"]["text"], "tid2");
}

#[test]
fn without_a_sign_in_hoist_says_what_to_run_and_changes_nothing() {
    let w = declared(&[("x", &project("acme/x", WORKER))]);
    let none = "echo '\n{\"error\":{\"kind\":\"command\",\"message\":\"No authentication token found. Run `cf auth login`\"}}' >&2; exit 1";
    let old =
        "echo '\n{\"error\":{\"kind\":\"api\",\"message\":\"no\",\"status\":401}}' >&2; exit 1";
    let few = "echo '{\"error\":{\"kind\":\"api\",\"message\":\"no\",\"status\":403}}' >&2; exit 1";
    let other = "echo 'NAME: cf - A command line tool'; exit 0";
    let no_right = format!("[ \"$3\" != create ] || {{ {few}; }}\n{CF}");
    let typo = "echo '[{\"id\":\"pr\",\"name\":\"Pages Read\",\"scopes\":[]}]'";
    let live = api(&[(W_LIST, 200, W_NONE)]);
    for (script, says) in [
        (none, "is not signed in to Cloudflare: run `cf auth login`"),
        (old, "run `cf auth login`"),
        (few, "cf auth login --force"),
        (other, "npm install -g cf"),
        (
            &no_right,
            "hoist could not get a token with the declared permissions",
        ),
        (typo, "no permission `Pages Write`"),
    ] {
        let path = signed_in(&w, script);
        let envs = [("PATH", path.as_str()), ("CLOUDFLARE_API_TOKEN", "")];
        let r = w.run(&live, &["plan", "--file", "projects/x/sync.toml"], &envs, 0);
        assert!(reason(&r, "api").contains(says), "{says}: {r}");
    }
    let envs = [("HOIST_CF", "/nowhere/cf"), ("CLOUDFLARE_API_TOKEN", "")];
    let args = ["apply", "--yes", "--file", "projects/x/sync.toml"];
    let r = w.run(&live, &args, &envs, 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("npm install -g cf"), "{why}");
    assert!(live.requests().is_empty());
}

#[test]
fn a_projects_own_permissions_win_and_a_wrong_one_is_refused_unquoted() {
    let own = "[cloudflare]\npermissions = [\"Pages Read\"]\n";
    let w = declared(&[("x", &project("acme/x", &format!("{own}{WORKER}")))]);
    let path = signed_in(&w, CF);
    let envs = [
        ("PATH", path.as_str()),
        ("CLOUDFLARE_API_TOKEN", ""),
        ("CLOUDFLARE_ACCOUNT_ID", ""),
    ];
    let args = ["plan", "--file", "projects/x/sync.toml"];
    let live = api(&[(VERIFY, 200, ACTIVE), (W_LIST, 200, W_NONE)]);
    w.run(&live, &args, &envs, 0);
    let made = log(&w, "cf.log").join("\n");
    assert!(made.contains(r#"[{"id":"pr"}]"#), "{made}");
    assert!(made.contains("com.cloudflare.api.account.acc"), "{made}");

    let shared = w.repo.path().join("projects/cloudflare.toml");
    fs::write(&shared, "permissions = [\"s3cr3t-key\"]\n").unwrap();
    let r = w.run(&live, &args, &envs, 3);
    let why = r["error"]["message"].as_str().unwrap();
    assert!(why.contains("no permission name"), "{why}");
}

#[test]
fn import_and_overview_share_one_token_per_run() {
    let shop = project("acme/shop", "");
    let blog = project("acme/blog", "");
    let w = declared(&[("shop", &shop), ("blog", &blog)]);
    let path = signed_in(&w, CF);
    let envs = [
        ("PATH", path.as_str()),
        ("CLOUDFLARE_API_TOKEN", ""),
        ("CLOUDFLARE_ACCOUNT_ID", ""),
    ];
    let mut routes = two_projects();
    routes.push((VERIFY, 200, ACTIVE.into()));
    let live = api_of(&routes);
    // `new` has no folder yet, and still gets the shared account.
    let new = "projects/new/sync.toml";
    let import = [
        "import",
        "--file",
        new,
        "--repo",
        "acme/shop",
        "--match",
        "shop",
    ];
    for args in [&["overview"][..], &import] {
        let r = w.run(&live, args, &envs, 1);
        assert!(r.to_string().contains("shop-api"), "{r}");
        let ran = log(&w, "cf.log");
        let made = ran.iter().filter(|l| l.contains(" create ")).count();
        assert_eq!(made, 1, "{ran:?}");
        assert!(ran.last().unwrap().contains("delete run1"));
    }
    live.assert_only_get();
}
