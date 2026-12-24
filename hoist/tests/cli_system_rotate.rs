//! `hoist secrets rotate <credential-id>` from system.toml and `hoist system stamp` (spec §17).

mod common;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{FakeApi, RouteSpec, hoist, stub};
use crypto_box::SecretKey;
use crypto_box::aead::OsRng;
use serde_json::Value;
use std::fs;
use std::path::Path;

const NOW: &str = "2026-11-27T12:00:00Z";
const CF_CANARY: &str = "hoist-canary-sys-rotate-cf";
const FLY_CANARY: &str = "FlyV1 canary-fly-new-token";

const HEAD: &str = r#"version = 1

[system]
name = "acme/x"
owner = "alice"

[[provider]]
id = "cloudflare"
capability = "dns+cdn"

[[provider]]
id = "fly"
capability = "paas.container"

[[provider]]
id = "npm"
capability = "registry.npm"
console = "https://npm.example/tokens"

[[provider]]
id = "github"
capability = "vcs+ci"

"#;

const CF_CRED: &str = r#"# the site token, rotated by hoist
[[credential]]
id = "site-deploy"
provider = "cloudflare"
kind = "api_token"
role = "deploy"
purpose = "Deploy the site"
owner = "alice"
created_at = "2026-08-01"   # old
created_by = "alice"
expires_at = "2026-12-01"
max_ttl = "90d"
provider_ref = "tok-1"
rotation = { strategy = "auto" }
storage = [
  { kind = "gh-secret", repo = "acme/x", key = "CLOUDFLARE_API_TOKEN" },
  { kind = "gh-env-secret", repo = "acme/x", env = "site", key = "CF_TOKEN" },
]

"#;

const NPM_CRED: &str = r#"[[credential]]
id = "npm-publish"
provider = "npm"
kind = "api_token"
role = "publish"
purpose = "Publish"
owner = "alice"
expires_at = "2027-01-01"
rotation = { strategy = "assisted", steps = ["open the token page", "create a granular token"] }
storage = [
  { kind = "gh-secret", repo = "acme/x", key = "NPM_TOKEN" },
  { kind = "sops", path = "env/prod.sops.yaml", key = "NPM_TOKEN" },
]
"#;

fn system(parts: &[&str]) -> String {
    let mut s = HEAD.to_string();
    for p in parts {
        s.push_str(p);
    }
    s
}

fn repo(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(common::tmpdir()).unwrap();
    fs::write(dir.path().join("system.toml"), text).unwrap();
    dir
}

fn keypair() -> (SecretKey, String) {
    let sk = SecretKey::generate(&mut OsRng);
    let b64 = STANDARD.encode(sk.public_key().as_bytes());
    (sk, format!(r#"{{"key_id":"kid-1","key":"{b64}"}}"#))
}

const TOKENS: &str = r#"{"success":true,"errors":[],"messages":[],"result":[
 {"id":"tok-0","name":"unrelated","status":"active","policies":[]},
 {"id":"tok-1","name":"hoist-site","status":"active","policies":[
  {"id":"p1","effect":"allow","resources":{"com.cloudflare.api.account.acc":"*"},
   "permission_groups":[{"id":"g-pages","name":"Pages Write"}]}]}]}"#;
const DELETED: &str = r#"{"success":true,"errors":[],"messages":[],"result":{"id":"x"}}"#;
const PUT_REPO: &str = "PUT /repos/acme/x/actions/secrets/CLOUDFLARE_API_TOKEN";
const PUT_ENV: &str = "PUT /repos/acme/x/environments/site/secrets/CF_TOKEN";
const VERIFY: &str = "GET /user/tokens/verify";
const DEL_OLD: &str = "DELETE /user/tokens/tok-1";
const DEL_NEW: &str = "DELETE /user/tokens/new-id";

fn minted() -> String {
    format!(
        r#"{{"success":true,"errors":[],"messages":[],"result":{{"id":"new-id","name":"hoist-site","value":"{CF_CANARY}"}}}}"#
    )
}

fn cf_api(key_json: &str, over: &[(&str, u16, &str)]) -> FakeApi {
    let minted = minted();
    let base: Vec<(&str, u16, &str)> = vec![
        ("GET /user/tokens", 200, TOKENS),
        ("POST /user/tokens", 200, &minted),
        (VERIFY, 200, "cloudflare/token_verify_active.json"),
        (
            "GET /repos/acme/x/actions/secrets/public-key",
            200,
            key_json,
        ),
        (
            "GET /repos/acme/x/environments/site/secrets/public-key",
            200,
            key_json,
        ),
        (PUT_REPO, 201, "empty.json"),
        (PUT_ENV, 201, "empty.json"),
        (DEL_OLD, 200, DELETED),
        (DEL_NEW, 200, DELETED),
    ];
    let routes: Vec<RouteSpec> = base
        .into_iter()
        .filter(|(k, ..)| !over.iter().any(|(o, ..)| o == k))
        .chain(over.iter().copied())
        .map(|(k, s, b)| (k, s, b, &[][..]))
        .collect();
    FakeApi::start(&routes)
}

struct Run {
    json: Value,
    all: String,
}

fn rotate(api: &FakeApi, dir: &Path, id: &str, code: i32) -> Run {
    let out = hoist()
        .env("HOIST_NOW", NOW)
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_CLOUDFLARE_API", api.url())
        .env("HOIST_FLY_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("GITHUB_TOKEN", "gh-test-token")
        .env("CLOUDFLARE_API_TOKEN", "cf-test-token")
        .env("CLOUDFLARE_ACCOUNT_ID", "acc")
        .arg("-C")
        .arg(dir)
        .args(["secrets", "rotate", id, "--json"])
        .assert()
        .code(code)
        .get_output()
        .clone();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let all = format!("{stdout}{}", String::from_utf8(out.stderr).unwrap());
    for canary in [CF_CANARY, FLY_CANARY, "test-token"] {
        assert!(!all.contains(canary), "{canary} leaked: {all}");
    }
    Run {
        json: serde_json::from_str(&stdout).unwrap_or(Value::Null),
        all,
    }
}

fn writes(api: &FakeApi) -> Vec<String> {
    api.requests()
        .iter()
        .filter(|r| r.method != "GET")
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

fn unseal(sk: &SecretKey, body: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap();
    let bytes = STANDARD
        .decode(body["encrypted_value"].as_str().unwrap())
        .unwrap();
    String::from_utf8(sk.unseal(&bytes).unwrap()).unwrap()
}

fn read(dir: &Path) -> String {
    fs::read_to_string(dir.join("system.toml")).unwrap()
}

#[test]
fn cloudflare_rotation_is_dual_phase_and_stamps_system_toml() {
    let text = system(&[CF_CRED, NPM_CRED]);
    let dir = repo(&text);
    let (sk, key_json) = keypair();
    let api = cf_api(&key_json, &[]);
    let run = rotate(&api, dir.path(), "site-deploy", 0);
    assert_eq!(run.json["command"], "secrets rotate");
    assert_eq!(run.json["exit_code"], 0);
    let reqs = api.requests();
    let pos = |m: &str, p: &str| {
        reqs.iter()
            .position(|r| r.method == m && r.path == p)
            .unwrap_or_else(|| panic!("no {m} {p}"))
    };
    let post = pos("POST", "/user/tokens");
    let verify_new = reqs
        .iter()
        .position(|r| {
            r.path == "/user/tokens/verify"
                && r.auth.as_deref() == Some(&format!("Bearer {CF_CANARY}"))
        })
        .expect("new token verified");
    let put1 = pos("PUT", "/repos/acme/x/actions/secrets/CLOUDFLARE_API_TOKEN");
    let put2 = pos("PUT", "/repos/acme/x/environments/site/secrets/CF_TOKEN");
    let del = pos("DELETE", "/user/tokens/tok-1");
    assert!(post < verify_new && verify_new < put1.min(put2), "{reqs:?}");
    assert!(put1.max(put2) < del, "old revoked last");
    assert_eq!(writes(&api).len(), 4, "{:?}", writes(&api));
    // The new value is sealed into both storages; the create body copies the old policies.
    for i in [put1, put2] {
        assert_eq!(unseal(&sk, reqs[i].body.as_ref().unwrap()), CF_CANARY);
    }
    let body: Value = serde_json::from_str(reqs[post].body.as_ref().unwrap()).unwrap();
    assert_eq!(body["name"], "hoist-site");
    assert_eq!(body["expires_on"], "2027-02-25T00:00:00Z");
    assert_eq!(body["policies"][0]["effect"], "allow");
    assert_eq!(
        body["policies"][0]["resources"]["com.cloudflare.api.account.acc"],
        "*"
    );
    assert_eq!(body["policies"][0]["permission_groups"][0]["id"], "g-pages");
    // The roll endpoint would kill the old value at once.
    assert!(!reqs.iter().any(|r| r.path.ends_with("/value")));
    // system.toml: stamped, comment kept, the other credential untouched.
    let after = read(dir.path());
    assert!(after.contains("# the site token, rotated by hoist"));
    assert!(after.contains(NPM_CRED), "other credential byte-identical");
    assert!(after.contains("created_at = \"2026-11-27\""));
    assert!(after.contains("expires_at = \"2027-02-25\""));
    assert!(after.contains("created_via = \"hoist secrets rotate site-deploy\""));
    assert!(after.contains("created_by = \"alice\""));
    assert!(after.contains("provider_ref = \"token id new-id\""));
    assert!(!after.contains(CF_CANARY));
    let items = run.json["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["kind"] == "stamp" && i["key"] == "site-deploy")
    );
    assert!(
        items.iter().any(|i| i["reason"] == "revoked tok-1"),
        "{items:?}"
    );
}

#[test]
fn failed_verification_revokes_the_new_token_and_touches_nothing_else() {
    let text = system(&[CF_CRED]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(
        &key_json,
        &[(VERIFY, 200, "cloudflare/token_verify_inactive.json")],
    );
    let run = rotate(&api, dir.path(), "site-deploy", 1);
    let w = writes(&api);
    assert!(w.contains(&DEL_NEW.to_string()), "{w:?}");
    assert!(!w.contains(&DEL_OLD.to_string()), "{w:?}");
    assert!(!w.iter().any(|x| x.starts_with("PUT")), "{w:?}");
    assert_eq!(read(dir.path()), text);
    assert!(
        run.json["items"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("failed: ")
    );
}

#[test]
fn partial_write_keeps_both_tokens_and_names_the_holders() {
    let text = system(&[CF_CRED]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_ENV, 500, "empty.json")]);
    let run = rotate(&api, dir.path(), "site-deploy", 1);
    let w = writes(&api);
    assert!(w.contains(&PUT_REPO.to_string()), "{w:?}");
    assert!(!w.iter().any(|x| x.starts_with("DELETE")), "{w:?}");
    assert!(run.all.contains("gh:CLOUDFLARE_API_TOKEN"), "{}", run.all);
    // A human step names the new token and where it is (and is not) stored.
    let steps = run.json["human_steps"].as_array().unwrap();
    let step = steps
        .iter()
        .find(|s| s["id"] == "partial:site-deploy")
        .unwrap_or_else(|| panic!("{steps:?}"));
    let title = step["title"].as_str().unwrap();
    assert!(title.contains("new-id"), "{title}");
    assert!(title.contains("gh:CLOUDFLARE_API_TOKEN"), "{title}");
    assert!(title.contains("CF_TOKEN"), "{title}");
    assert!(
        title.contains("hoist secrets rotate site-deploy"),
        "{title}"
    );
    // The new id is recorded so a rerun revokes it; nothing else changes.
    let after = read(dir.path());
    assert_eq!(
        after,
        text.replace(
            r#"rotation = { strategy = "auto" }"#,
            r#"rotation = { strategy = "auto", pending_ref = "new-id" }"#
        ),
        "{after}"
    );
    assert!(!after.contains(CF_CANARY));
}

#[test]
fn rerun_after_a_partial_write_revokes_the_pending_token_too() {
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#,
    )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[("DELETE /user/tokens/tok-p", 200, DELETED)]);
    let run = rotate(&api, dir.path(), "site-deploy", 0);
    let w = writes(&api);
    assert_eq!(
        w.iter().filter(|x| *x == "POST /user/tokens").count(),
        1,
        "{w:?}"
    );
    let at = |x: &str| {
        w.iter()
            .position(|y| y == x)
            .unwrap_or_else(|| panic!("{x}: {w:?}"))
    };
    let puts = at(PUT_REPO).max(at(PUT_ENV));
    assert!(puts < at("DELETE /user/tokens/tok-p"), "{w:?}");
    assert!(puts < at(DEL_OLD), "{w:?}");
    assert_eq!(
        w.last().map(String::as_str),
        Some(DEL_OLD),
        "old revoked last"
    );
    let after = read(dir.path());
    assert!(!after.contains("pending_ref"), "{after}");
    assert!(
        after.contains(r#"rotation = { strategy = "auto" }"#),
        "{after}"
    );
    assert!(
        after.contains("provider_ref = \"token id new-id\""),
        "{after}"
    );
    let items = run.json["items"].as_array().unwrap();
    assert!(
        items.iter().any(|i| i["reason"] == "revoked tok-p"),
        "{items:?}"
    );
}

#[test]
fn rerun_never_revokes_the_token_it_just_minted() {
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "new-id" }"#,
    )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[]);
    rotate(&api, dir.path(), "site-deploy", 0);
    let w = writes(&api);
    assert!(!w.contains(&DEL_NEW.to_string()), "{w:?}");
    assert!(!read(dir.path()).contains("pending_ref"));
}

#[test]
fn assisted_and_manual_make_no_requests_and_list_human_steps() {
    let manual = NPM_CRED
        .replace("assisted", "manual")
        .replace("npm-publish", "npm-manual");
    let text = system(&[NPM_CRED, "\n", &manual]);
    let dir = repo(&text);
    let api = cf_api("{}", &[]);
    let run = rotate(&api, dir.path(), "npm-publish", 2);
    assert!(api.requests().is_empty());
    assert_eq!(read(dir.path()), text);
    let items = run.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["area"], "system");
    assert_eq!(items[0]["kind"], "rotation");
    assert_eq!(items[0]["key"], "npm-publish");
    assert_eq!(items[0]["action"], "pending");
    assert_eq!(items[0]["reason"], "assisted: human steps");
    let steps = run.json["human_steps"].as_array().unwrap();
    let ids: Vec<&str> = steps.iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids[0], "rotate:npm-publish:1");
    assert_eq!(ids[1], "rotate:npm-publish:2");
    assert_eq!(*ids.last().unwrap(), "stamp:npm-publish");
    assert_eq!(steps.len(), 5, "2 steps + 2 storages + stamp: {steps:?}");
    assert_eq!(steps[0]["url"], "https://npm.example/tokens");
    assert!(
        steps[2]["title"]
            .as_str()
            .unwrap()
            .contains("hoist secrets set NPM_TOKEN")
    );
    assert!(
        steps[3]["title"]
            .as_str()
            .unwrap()
            .contains("hoist secrets edit env/prod.sops.yaml")
    );
    assert!(
        steps[4]["title"]
            .as_str()
            .unwrap()
            .contains("hoist system stamp npm-publish --created YYYY-MM-DD --expires YYYY-MM-DD")
    );
    run_manual(&api, dir.path());
}

fn run_manual(api: &FakeApi, dir: &Path) {
    let run = rotate(api, dir, "npm-manual", 2);
    assert_eq!(run.json["items"][0]["reason"], "manual: human steps");
    assert!(api.requests().is_empty());
}

#[test]
fn preflight_errors_exit_3_before_any_write() {
    let (_, key_json) = keypair();
    let sops = CF_CRED.replace(
        "{ kind = \"gh-env-secret\", repo = \"acme/x\", env = \"site\", key = \"CF_TOKEN\" },",
        "{ kind = \"sops\", path = \"env/p.sops.yaml\", key = \"CF_TOKEN\" },",
    );
    let npm_auto = NPM_CRED.replace("assisted", "auto");
    let no_ref = CF_CRED.replace("provider_ref = \"tok-1\"\n", "");
    let unknown_ref = CF_CRED.replace("tok-1\"", "tok-missing\"");
    let revoked = CF_CRED.replace("provider_ref", "status = \"revoked\"\nprovider_ref");
    for (text, needle) in [
        (
            system(&[&sops]),
            "cannot be written by hoist; set rotation.strategy = \"assisted\"",
        ),
        (
            system(&[&npm_auto]),
            "auto rotation supports cloudflare and fly; use assisted",
        ),
        (system(&[&no_ref]), "provider_ref"),
        (system(&[&unknown_ref]), "tok-missing"),
        (system(&[&revoked]), "not active"),
    ] {
        let dir = repo(&text);
        let api = cf_api(&key_json, &[]);
        let id = if text.contains("npm-publish") {
            "npm-publish"
        } else {
            "site-deploy"
        };
        let run = rotate(&api, dir.path(), id, 3);
        let _ = run;
        assert!(writes(&api).is_empty(), "{needle}: {:?}", writes(&api));
        assert_eq!(read(dir.path()), text);
        let out = hoist()
            .env("HOIST_NOW", NOW)
            .env("HOIST_GITHUB_API", api.url())
            .env("HOIST_CLOUDFLARE_API", api.url())
            .env("GITHUB_TOKEN", "gh-test-token")
            .env("CLOUDFLARE_API_TOKEN", "cf-test-token")
            .arg("-C")
            .arg(dir.path())
            .args(["secrets", "rotate", id])
            .assert()
            .code(3)
            .get_output()
            .stderr
            .clone();
        let err = String::from_utf8(out).unwrap();
        assert!(err.contains(needle), "{needle} not in {err}");
    }
}

#[test]
fn missing_cloudflare_token_exits_3_without_requests() {
    let dir = repo(&system(&[CF_CRED]));
    let api = cf_api("{}", &[]);
    hoist()
        .env("GITHUB_TOKEN", "gh-test-token")
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_CLOUDFLARE_API", api.url())
        .arg("-C")
        .arg(dir.path())
        .args(["secrets", "rotate", "site-deploy"])
        .assert()
        .code(3);
    assert!(api.requests().is_empty());
}

#[test]
fn legacy_unknown_name_message_mentions_credential_ids() {
    let dir = repo(&system(&[CF_CRED]));
    let out = hoist()
        .arg("-C")
        .arg(dir.path())
        .args(["secrets", "rotate", "NOPE"])
        .assert()
        .code(3)
        .get_output()
        .stderr
        .clone();
    let err = String::from_utf8(out).unwrap();
    assert!(
        err.contains("only minted secrets can be rotated: CLOUDFLARE_API_TOKEN"),
        "{err}"
    );
    assert!(err.contains("(or a system.toml credential id)"), "{err}");
}

#[test]
fn fly_rotation_creates_imports_over_stdin_and_revokes_old() {
    let fly_cred = r#"[[credential]]
id = "fly-deploy"
provider = "fly"
kind = "deploy_token"
role = "deploy"
purpose = "Deploy"
owner = "alice"
expires_at = "2026-12-20"
rotate_every = "30d"
provider_ref = "old-id"
rotation = { strategy = "auto" }
storage = [
  { kind = "fly-secret", app = "myapp", key = "FLY_KEY" },
  { kind = "gh-secret", repo = "acme/x", key = "FLY_API_TOKEN" },
]
"#;
    let text = system(&[fly_cred]);
    let dir = repo(&text);
    let tools = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let t = tools.path().display();
    let script = format!(
        r#"case "$1 $2" in
"tokens list") if [ -f '{t}/listed' ]; then echo '[{{"id":"old-id"}},{{"id":"new-fly-id"}}]'; else touch '{t}/listed'; echo '[{{"id":"old-id"}}]'; fi;;
"tokens create") echo "{FLY_CANARY}";;
"secrets import") cat > '{t}/import.in';;
esac"#
    );
    let fly = stub(tools.path(), "fly", &script);
    let (sk, key_json) = keypair();
    let key_route = key_json.as_str();
    let routes: Vec<RouteSpec> = vec![
        ("GET /apps/myapp", 200, r#"{"name":"myapp"}"#, &[]),
        (
            "GET /repos/acme/x/actions/secrets/public-key",
            200,
            key_route,
            &[],
        ),
        (
            "PUT /repos/acme/x/actions/secrets/FLY_API_TOKEN",
            201,
            "empty.json",
            &[],
        ),
    ];
    let api = FakeApi::start(&routes);
    let out = hoist()
        .env("HOIST_NOW", NOW)
        .env("HOIST_FLY", &fly)
        .env("HOIST_FLY_API", api.url())
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("GITHUB_TOKEN", "gh-test-token")
        .env("FLY_API_TOKEN", "fly-test-token")
        .arg("-C")
        .arg(dir.path())
        .args(["secrets", "rotate", "fly-deploy", "--json"])
        .assert()
        .code(0)
        .get_output()
        .clone();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!all.contains("canary-fly-new-token"), "{all}");
    let log = fs::read_to_string(tools.path().join("fly.log")).unwrap();
    assert!(!log.contains("canary-fly-new-token"), "argv leaked: {log}");
    let cmds: Vec<&str> = log
        .lines()
        .map(|l| l.split(" env:").next().unwrap())
        .collect();
    assert_eq!(
        cmds,
        [
            "tokens list -a myapp --json",
            "tokens create deploy -a myapp --expiry 720h",
            "tokens list -a myapp --json",
            "secrets import --stage -a myapp",
            "secrets deploy -a myapp",
            "tokens revoke old-id",
        ]
    );
    let imported = fs::read_to_string(tools.path().join("import.in")).unwrap();
    assert_eq!(imported, format!("FLY_KEY={FLY_CANARY}\n"));
    let reqs = api.requests();
    let probe = reqs
        .iter()
        .find(|r| r.path == "/apps/myapp")
        .expect("new token tested");
    assert!(
        probe
            .auth
            .as_deref()
            .unwrap()
            .contains("canary-fly-new-token")
    );
    let put = reqs.iter().find(|r| r.method == "PUT").unwrap();
    assert_eq!(unseal(&sk, put.body.as_ref().unwrap()), FLY_CANARY);
    let after = read(dir.path());
    assert!(
        after.contains("provider_ref = \"token id new-fly-id\""),
        "{after}"
    );
    assert!(after.contains("created_at = \"2026-11-27\""));
    assert!(after.contains("expires_at = \"2026-12-27\""));
}

fn bare(api: &FakeApi, dir: &Path, args: &[&str], verbose: bool) -> std::process::Output {
    let mut cmd = hoist();
    cmd.env("HOIST_NOW", NOW)
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_CLOUDFLARE_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("GITHUB_TOKEN", "gh-test-token")
        .env("CLOUDFLARE_API_TOKEN", "cf-test-token")
        .env("CLOUDFLARE_ACCOUNT_ID", "acc")
        .arg("-C")
        .arg(dir)
        .args(args);
    if verbose {
        cmd.arg("-v");
    }
    cmd.output().unwrap()
}

#[test]
fn create_body_copies_the_old_condition_and_not_before() {
    let tokens = TOKENS.replace(
        r#""name":"hoist-site","status":"active","#,
        r#""name":"hoist-site","status":"active","not_before":"2026-01-01T00:00:00Z","condition":{"request.ip":{"in":["10.0.0.0/8"],"not_in":["10.1.0.0/16"]}},"#,
    );
    assert_ne!(tokens, TOKENS);
    let dir = repo(&system(&[CF_CRED]));
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[("GET /user/tokens", 200, &tokens)]);
    rotate(&api, dir.path(), "site-deploy", 0);
    let reqs = api.requests();
    let post = reqs
        .iter()
        .find(|r| r.method == "POST" && r.path == "/user/tokens")
        .unwrap();
    let body: Value = serde_json::from_str(post.body.as_ref().unwrap()).unwrap();
    assert_eq!(body["condition"]["request.ip"]["in"][0], "10.0.0.0/8");
    assert_eq!(body["condition"]["request.ip"]["not_in"][0], "10.1.0.0/16");
    assert_eq!(body["not_before"], "2026-01-01T00:00:00Z");
}

#[test]
fn first_storage_write_failing_revokes_the_new_token_and_changes_nothing() {
    let text = system(&[CF_CRED]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_REPO, 422, "empty.json")]);
    let run = rotate(&api, dir.path(), "site-deploy", 1);
    let w = writes(&api);
    assert!(w.contains(&DEL_NEW.to_string()), "{w:?}");
    assert!(!w.contains(&DEL_OLD.to_string()), "{w:?}");
    assert!(!w.contains(&PUT_ENV.to_string()), "{w:?}");
    assert_eq!(read(dir.path()), text);
    assert!(run.all.contains("nothing was written"), "{}", run.all);
}

#[test]
fn failing_to_revoke_the_old_token_is_a_human_step_and_still_stamps() {
    let dir = repo(&system(&[CF_CRED]));
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(DEL_OLD, 500, "empty.json")]);
    let run = rotate(&api, dir.path(), "site-deploy", 1);
    let steps = run.json["human_steps"].as_array().unwrap();
    assert!(
        steps.iter().any(|s| s["id"] == "revoke-token:tok-1"),
        "{steps:?}"
    );
    let after = read(dir.path());
    assert!(after.contains("created_at = \"2026-11-27\""), "{after}");
    assert!(after.contains("provider_ref = \"token id new-id\""));
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "no temp file left behind: {names:?}");
}

#[test]
fn verbose_rotation_never_prints_a_token_value() {
    let dir = repo(&system(&[CF_CRED]));
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[]);
    let out = bare(
        &api,
        dir.path(),
        &["secrets", "rotate", "site-deploy", "--json"],
        true,
    );
    assert_eq!(out.status.code(), Some(0));
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!all.is_empty());
    for canary in [CF_CANARY, "test-token", "encrypted_value"] {
        assert!(!all.contains(canary), "{canary} leaked: {all}");
    }
}

#[test]
fn legacy_rotation_still_runs_with_a_valid_system_toml() {
    let dir = repo(&system(&[CF_CRED]));
    let api = cf_api("{}", &[]);
    let out = bare(
        &api,
        dir.path(),
        &["secrets", "rotate", "CLOUDFLARE_API_TOKEN"],
        false,
    );
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    // No hoist.toml here: the legacy path reports its own config error, not a system rotation.
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(!err.contains("only minted secrets"), "{err}");
    assert!(writes(&api).is_empty());
    assert!(!api.requests().iter().any(|r| r.path == "/user/tokens"));
}

#[test]
fn invalid_system_toml_breaks_other_names_but_not_the_legacy_secret() {
    let dir = repo("version = 1\n[[credential\n");
    let api = cf_api("{}", &[]);
    let legacy = bare(
        &api,
        dir.path(),
        &["secrets", "rotate", "CLOUDFLARE_API_TOKEN"],
        false,
    );
    let err = String::from_utf8_lossy(&legacy.stderr).to_string();
    assert_eq!(legacy.status.code(), Some(3), "{err}");
    assert!(
        !err.contains("system.toml"),
        "legacy path ignores it: {err}"
    );
    let other = bare(
        &api,
        dir.path(),
        &["secrets", "rotate", "site-deploy"],
        false,
    );
    let err = String::from_utf8_lossy(&other.stderr).to_string();
    assert_eq!(other.status.code(), Some(3), "{err}");
    assert!(err.contains("system.toml"), "{err}");
    assert!(!err.contains("only minted secrets"), "{err}");
}

const FLY_CRED: &str = r#"[[credential]]
id = "fly-deploy"
provider = "fly"
kind = "deploy_token"
role = "deploy"
purpose = "Deploy"
owner = "alice"
expires_at = "2026-12-20"
rotate_every = "30d"
provider_ref = "REF"
rotation = { strategy = "auto" }
storage = [
  { kind = "fly-secret", app = "myapp", key = "FLY_KEY" },
]
"#;

fn fly_rotate(list: &str, reference: &str, code: i32) -> (String, String, String) {
    let text = system(&[&FLY_CRED.replace("REF", reference)]);
    let dir = repo(&text);
    let tools = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let t = tools.path().display();
    let script = format!(
        r#"case "$1 $2" in
"tokens list") if [ -f '{t}/listed' ]; then echo '[{{"id":"old-id","name":"deploy"}},{{"id":"new-fly-id"}}]'; else touch '{t}/listed'; echo '{list}'; fi;;
"tokens create") echo "{FLY_CANARY}";;
"secrets import") cat > '{t}/import.in';;
esac"#
    );
    let fly = stub(tools.path(), "fly", &script);
    let api = FakeApi::start(&[("GET /apps/myapp", 200, r#"{"name":"myapp"}"#, &[])]);
    hoist()
        .env("HOIST_NOW", NOW)
        .env("HOIST_FLY", &fly)
        .env("HOIST_FLY_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("FLY_API_TOKEN", "fly-test-token")
        .arg("-C")
        .arg(dir.path())
        .args(["secrets", "rotate", "fly-deploy"])
        .assert()
        .code(code);
    let log = fs::read_to_string(tools.path().join("fly.log")).unwrap_or_default();
    (log, read(dir.path()), text)
}

#[test]
fn fly_name_ref_resolves_to_the_token_id_before_any_write() {
    let (log, _, _) = fly_rotate(r#"[{"id":"old-id","name":"deploy"}]"#, "deploy", 0);
    assert!(log.contains("tokens revoke old-id"), "{log}");
}

#[test]
fn fly_unresolvable_ref_exits_3_before_any_write() {
    let (log, after, text) = fly_rotate(r#"[{"id":"old-id","name":"deploy"}]"#, "nope", 3);
    assert!(
        !log.contains("create") && !log.contains("import") && !log.contains("revoke"),
        "{log}"
    );
    assert_eq!(after, text);
}

// ---- `hoist system stamp` ----

fn stamp(dir: &Path, args: &[&str], code: i32) -> Value {
    let out = hoist()
        .arg("-C")
        .arg(dir)
        .args(["system", "stamp"])
        .args(args)
        .arg("--json")
        .assert()
        .code(code)
        .get_output()
        .clone();
    serde_json::from_slice(&out.stdout).unwrap_or(Value::Null)
}

#[test]
fn stamp_edits_only_that_credential_and_is_idempotent() {
    let text = system(&[CF_CRED, NPM_CRED]);
    let dir = repo(&text);
    let args = [
        "npm-publish",
        "--created",
        "2026-11-27",
        "--expires",
        "2027-02-25",
        "--by",
        "bob",
        "--via",
        "npm website",
        "--ref",
        "tok-9",
    ];
    let r = stamp(dir.path(), &args, 0);
    assert_eq!(r["command"], "system stamp");
    assert_eq!(r["items"][0]["area"], "system");
    assert_eq!(r["items"][0]["kind"], "stamp");
    assert_eq!(r["items"][0]["key"], "npm-publish");
    assert_eq!(r["items"][0]["action"], "update");
    let after = read(dir.path());
    assert!(after.contains("# the site token, rotated by hoist"));
    assert!(after.contains(CF_CRED), "other credential byte-identical");
    assert!(after.contains("created_at = \"2026-11-27\""));
    assert!(after.contains("expires_at = \"2027-02-25\""));
    assert!(after.contains("created_by = \"bob\""));
    assert!(after.contains("created_via = \"npm website\""));
    assert!(after.contains("provider_ref = \"tok-9\""));
    assert!(!after.contains("expires_at = \"2027-01-01\""));
    let again = stamp(dir.path(), &args, 0);
    assert_eq!(again["items"][0]["action"], "ok");
    assert_eq!(read(dir.path()), after);
    // `never` and a custom --file.
    stamp(
        dir.path(),
        &[
            "npm-publish",
            "--created",
            "2026-11-27",
            "--expires",
            "never",
        ],
        0,
    );
    assert!(read(dir.path()).contains("expires_at = \"never\""));
}

#[test]
fn stamp_rejects_unknown_ids_and_bad_dates_without_writing() {
    let text = system(&[CF_CRED]);
    let dir = repo(&text);
    stamp(dir.path(), &["nope", "--created", "2026-11-27"], 3);
    stamp(dir.path(), &["site-deploy", "--created", "2026-13-01"], 3);
    stamp(
        dir.path(),
        &[
            "site-deploy",
            "--created",
            "2026-11-27",
            "--expires",
            "soon",
        ],
        3,
    );
    assert_eq!(read(dir.path()), text);
}

struct FlyRun {
    log: Vec<String>,
    after: String,
    text: String,
    json: Value,
    tools: tempfile::TempDir,
}

/// Rotate `fly-deploy` (provider_ref `old-id`, one fly-secret storage) with a `fly` stub whose
/// `first` case arms run before the defaults, and `GET /apps/myapp` answering `probe`.
fn fly_case(first: &str, probe: u16, code: i32) -> FlyRun {
    fly_case_with(&FLY_CRED.replace("REF", "old-id"), first, probe, code)
}

/// `fly_case` with this credential text.
fn fly_case_with(cred: &str, first: &str, probe: u16, code: i32) -> FlyRun {
    let text = system(&[cred]);
    let dir = repo(&text);
    let tools = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let t = tools.path().display();
    let d = dir.path().display();
    let first = first
        .replace("{t}", &t.to_string())
        .replace("{d}", &d.to_string());
    let script = format!(
        r#"case "$1 $2" in
{first}
"tokens list") if [ -f '{t}/listed' ]; then echo '[{{"id":"old-id"}},{{"id":"new-fly-id"}}]'; else touch '{t}/listed'; echo '[{{"id":"old-id"}}]'; fi;;
"tokens create") echo "{FLY_CANARY}";;
"secrets import") cat > '{t}/import.in';;
esac"#
    );
    let fly = stub(tools.path(), "fly", &script);
    let api = FakeApi::start(&[("GET /apps/myapp", probe, r#"{"name":"myapp"}"#, &[])]);
    let out = hoist()
        .env("HOIST_NOW", NOW)
        .env("HOIST_FLY", &fly)
        .env("HOIST_FLY_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("FLY_API_TOKEN", "fly-test-token")
        .arg("-C")
        .arg(dir.path())
        .args(["secrets", "rotate", "fly-deploy", "--json"])
        .assert()
        .code(code)
        .get_output()
        .clone();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!all.contains("canary-fly-new-token"), "{all}");
    let log = fs::read_to_string(tools.path().join("fly.log")).unwrap_or_default();
    assert!(!log.contains("canary-fly-new-token"), "argv leaked: {log}");
    FlyRun {
        log: log
            .lines()
            .map(|l| l.split(" env:").next().unwrap().to_string())
            .collect(),
        after: read(dir.path()),
        text,
        json: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
        tools,
    }
}

#[test]
fn fly_failed_test_revokes_only_the_new_token() {
    let run = fly_case("", 401, 1);
    assert!(
        run.log.contains(&"tokens revoke new-fly-id".to_string()),
        "{:?}",
        run.log
    );
    assert!(
        !run.log.contains(&"tokens revoke old-id".to_string()),
        "{:?}",
        run.log
    );
    assert!(
        !run.log.iter().any(|l| l.starts_with("secrets import")),
        "{:?}",
        run.log
    );
    assert_eq!(run.after, run.text);
}

/// `run` revoked nothing and recorded the new token for the next rotation.
fn assert_fly_kept(run: &FlyRun) {
    assert!(
        !run.log.iter().any(|l| l.starts_with("tokens revoke")),
        "{:?}",
        run.log
    );
    assert_eq!(
        run.after,
        run.text.replace(
            r#"rotation = { strategy = "auto" }"#,
            r#"rotation = { strategy = "auto", pending_ref = "new-fly-id" }"#
        )
    );
    let title = run.json["human_steps"][0]["title"].as_str().unwrap();
    assert!(title.contains("new-fly-id"), "{title}");
    assert!(title.contains("hoist secrets rotate fly-deploy"), "{title}");
}

#[test]
fn fly_failed_secrets_import_keeps_both_tokens() {
    // The import may have stored the value before it failed.
    let run = fly_case(r#""secrets import") cat > /dev/null; exit 1;;"#, 200, 1);
    assert_fly_kept(&run);
    assert!(
        !run.log.iter().any(|l| l.starts_with("secrets deploy")),
        "{:?}",
        run.log
    );
    let all = run.json.to_string();
    assert!(all.contains("may be stored in fly:"), "{all}");
    assert!(!all.contains("is stored in"), "{all}");
}

#[test]
fn fly_failed_deploy_keeps_both_tokens_and_a_rerun_finishes() {
    let run = fly_case(
        r#""secrets deploy") echo 'Error: health checks failed' >&2; exit 1;;"#,
        200,
        1,
    );
    assert_fly_kept(&run);
    let all = run.json.to_string();
    assert!(all.contains("fly secrets deploy -a myapp"), "{all}");
    assert!(all.contains("may still run the old value"), "{all}");
    // The rerun mints a fresh token and, once it is live, revokes the kept one and the old one.
    let again = fly_case_with(&fly_cred_pending("kept-id"), "", 200, 0);
    let at = |l: &str| again.log.iter().position(|x| x == l).expect(l);
    assert!(at("secrets deploy -a myapp") < at("tokens revoke kept-id"));
    assert!(at("tokens revoke kept-id") < at("tokens revoke old-id"));
    assert!(!again.after.contains("pending_ref"), "{}", again.after);
}

const NO_MACHINES: &str = r#""secrets deploy") echo 'Error: no machines available to deploy' >&2; exit 1;;
"machine list") echo 'LIST';;"#;

#[test]
fn fly_app_without_machines_takes_the_secret_for_its_first_deploy() {
    for list in ["[]", "null"] {
        let run = fly_case(&NO_MACHINES.replace("LIST", list), 200, 0);
        assert!(
            run.log.contains(&"tokens revoke old-id".to_string()),
            "{:?}",
            run.log
        );
    }
}

#[test]
fn fly_machines_the_deploy_does_not_manage_keep_both_tokens() {
    // They still run the old value.
    let run = fly_case(&NO_MACHINES.replace("LIST", r#"[{"id":"m1"}]"#), 200, 1);
    assert_fly_kept(&run);
    let run = fly_case(&NO_MACHINES.replace("echo 'LIST'", "exit 1"), 200, 1);
    assert_fly_kept(&run);
}

#[test]
fn an_unanswered_first_write_keeps_and_records_the_new_token() {
    let text = system(&[&CF_CRED.replace(r#"provider_ref = "tok-1""#, NAME_REF)]);
    let (_, key_json) = keypair();
    for status in [500, 0] {
        let dir = repo(&text);
        let first = minted().replace("new-id", "kept-id");
        let api = cf_api(
            &key_json,
            &[(PUT_REPO, status, "{}"), ("POST /user/tokens", 200, &first)],
        );
        let run = rotate(&api, dir.path(), "site-deploy", 1);
        let w = writes(&api);
        assert!(!w.iter().any(|x| x.starts_with("DELETE")), "{w:?}");
        assert!(!w.contains(&PUT_ENV.to_string()), "{w:?}");
        let step = &run.json["human_steps"][0];
        assert_eq!(step["id"], "partial:site-deploy");
        let title = step["title"].as_str().unwrap();
        assert!(
            title.contains("new token kept-id may be stored in gh:CLOUDFLARE_API_TOKEN"),
            "{title}"
        );
        assert!(
            title.contains("hoist secrets rotate site-deploy"),
            "{title}"
        );
        assert!(!run.all.contains("is stored in"), "{}", run.all);
        let after = read(dir.path());
        assert!(after.contains(r#"pending_ref = "kept-id""#), "{after}");
        assert!(
            after.contains(r#"provider_ref = "token id tok-1""#),
            "{after}"
        );
        // The rerun stores a fresh token everywhere, then revokes the kept one and the old one.
        let api = cf_api(&key_json, &[("DELETE /user/tokens/kept-id", 200, DELETED)]);
        rotate(&api, dir.path(), "site-deploy", 0);
        let w = writes(&api);
        let n = w.len();
        assert_eq!(
            w[n - 2..],
            ["DELETE /user/tokens/kept-id", DEL_OLD],
            "{w:?}"
        );
        assert!(!read(dir.path()).contains("pending_ref"));
    }
}

#[test]
fn a_refused_second_of_three_writes_keeps_both_tokens() {
    let third = r#"  { kind = "gh-secret", repo = "acme/x", key = "THIRD" },"#;
    let text = system(&[&CF_CRED.replace(
        "key = \"CF_TOKEN\" },",
        &format!("key = \"CF_TOKEN\" }},\n{third}"),
    )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_ENV, 422, "empty.json")]);
    let run = rotate(&api, dir.path(), "site-deploy", 1);
    let w = writes(&api);
    assert!(
        !w.iter()
            .any(|x| x.starts_with("DELETE") || x.ends_with("THIRD")),
        "{w:?}"
    );
    let title = run.json["human_steps"][0]["title"].as_str().unwrap();
    assert!(
        title.contains("is stored in gh:CLOUDFLARE_API_TOKEN"),
        "{title}"
    );
    assert!(
        title.contains("not in ") && title.contains("THIRD"),
        "{title}"
    );
    assert!(!title.contains("may be stored"), "{title}");
    assert!(read(dir.path()).contains(r#"pending_ref = "new-id""#));
}

#[test]
fn fly_old_token_is_revoked_last_after_the_stamp() {
    let run = fly_case(
        r#""tokens revoke") cp '{d}/system.toml' '{t}/at-revoke.toml';;"#,
        200,
        0,
    );
    assert_eq!(
        run.log,
        [
            "tokens list -a myapp --json",
            "tokens create deploy -a myapp --expiry 720h",
            "tokens list -a myapp --json",
            "secrets import --stage -a myapp",
            "secrets deploy -a myapp",
            "tokens revoke old-id",
        ]
    );
    let at_revoke = fs::read_to_string(run.tools.path().join("at-revoke.toml")).unwrap();
    assert!(
        at_revoke.contains("created_at = \"2026-11-27\""),
        "{at_revoke}"
    );
    assert!(
        at_revoke.contains("provider_ref = \"token id new-fly-id\""),
        "{at_revoke}"
    );
    // Killed here, a rerun must still find the old token.
    assert!(
        at_revoke.contains(r#"pending_ref = "old-id""#),
        "{at_revoke}"
    );
    assert!(!run.after.contains("pending_ref"), "{}", run.after);
}

#[test]
fn stamp_failure_step_names_the_new_token_ref() {
    // The file breaks during the rotation, so the stamp cannot be written.
    let run = fly_case(
        r#""secrets import") cat > /dev/null; echo '[[credential' >> '{d}/system.toml';;"#,
        200,
        1,
    );
    let steps = run.json["human_steps"].as_array().unwrap();
    let step = steps
        .iter()
        .find(|s| s["id"] == "stamp:fly-deploy")
        .unwrap_or_else(|| panic!("{steps:?}"));
    let title = step["title"].as_str().unwrap();
    assert!(
        title.contains("hoist system stamp fly-deploy --created 2026-11-27")
            && title.contains("--ref new-fly-id"),
        "{title}"
    );
    assert!(
        run.log.contains(&"tokens revoke old-id".to_string()),
        "{:?}",
        run.log
    );
}

#[test]
fn failed_stamp_keeps_pending_tokens_live_and_recorded() {
    // The stamp cannot be written, so pending_ref still names the pending token: it is not
    // revoked now (the next rotation revokes it), and the old token, replaced everywhere, is.
    // The new id, recorded before the import, stays too: ignored once provider_ref names it.
    let cred = FLY_CRED.replace("REF", "old-id").replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#,
    );
    let run = fly_case_with(
        &cred,
        r#""secrets import") cat > /dev/null; echo '[[credential' >> '{d}/system.toml';;"#,
        200,
        1,
    );
    assert!(
        !run.log.contains(&"tokens revoke tok-p".to_string()),
        "{:?}",
        run.log
    );
    assert!(
        run.log.contains(&"tokens revoke old-id".to_string()),
        "{:?}",
        run.log
    );
    assert!(
        run.after.contains(r#"pending_ref = "tok-p new-fly-id""#),
        "{}",
        run.after
    );
    let items = run.json["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["action"] == "pending" && i["reason"].as_str().unwrap().contains("tok-p")),
        "{items:?}"
    );
}

#[test]
fn stamp_ref_leaves_pending_ref_for_the_next_rotation() {
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#,
    )]);
    let dir = repo(&text);
    stamp(
        dir.path(),
        &["site-deploy", "--created", "2026-11-27", "--ref", "tok-9"],
        0,
    );
    let after = read(dir.path());
    assert!(after.contains(r#"pending_ref = "tok-p""#), "{after}");
    assert!(after.contains(r#"provider_ref = "tok-9""#), "{after}");
}

const NAME_REF: &str = r#"provider_ref = "hoist-site""#;

#[test]
fn partial_write_with_a_name_ref_pins_the_old_token_id() {
    let text = system(&[&CF_CRED.replace(r#"provider_ref = "tok-1""#, NAME_REF)]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_ENV, 500, "empty.json")]);
    rotate(&api, dir.path(), "site-deploy", 1);
    let after = read(dir.path());
    assert!(
        after.contains(r#"provider_ref = "token id tok-1""#),
        "{after}"
    );
    assert!(after.contains(r#"pending_ref = "new-id""#), "{after}");
}

/// The token list after a partial rotation: the pending token reuses the old one's name.
const TWO_NAMED: &str = r#"{"success":true,"errors":[],"messages":[],"result":[
 {"id":"tok-p","name":"hoist-site","status":"active","policies":[
  {"id":"p2","effect":"allow","resources":{"com.cloudflare.api.account.acc":"*"},
   "permission_groups":[{"id":"g-pages","name":"Pages Write"}]}]},
 {"id":"tok-1","name":"hoist-site","status":"active","policies":[
  {"id":"p1","effect":"allow","resources":{"com.cloudflare.api.account.acc":"*"},
   "permission_groups":[{"id":"g-pages","name":"Pages Write"}]}]}]}"#;

#[test]
fn rerun_with_a_name_ref_skips_pending_tokens_and_revokes_the_old_one() {
    let text = system(&[&CF_CRED
        .replace(r#"provider_ref = "tok-1""#, NAME_REF)
        .replace(
            r#"rotation = { strategy = "auto" }"#,
            r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#,
        )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(
        &key_json,
        &[
            ("GET /user/tokens", 200, TWO_NAMED),
            ("DELETE /user/tokens/tok-p", 200, DELETED),
        ],
    );
    rotate(&api, dir.path(), "site-deploy", 0);
    let w = writes(&api);
    assert!(
        w.contains(&"DELETE /user/tokens/tok-p".to_string()),
        "{w:?}"
    );
    assert_eq!(w.last().map(String::as_str), Some(DEL_OLD), "{w:?}");
    assert!(!read(dir.path()).contains("pending_ref"));
}

#[test]
fn ambiguous_cloudflare_name_ref_exits_3_before_any_write() {
    let text = system(&[&CF_CRED.replace(r#"provider_ref = "tok-1""#, NAME_REF)]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[("GET /user/tokens", 200, TWO_NAMED)]);
    let run = rotate(&api, dir.path(), "site-deploy", 3);
    assert!(writes(&api).is_empty(), "{:?}", writes(&api));
    assert!(
        run.all.contains("matches 2 Cloudflare tokens"),
        "{}",
        run.all
    );
    assert!(run.all.contains("--ref"), "{}", run.all);
    assert_eq!(read(dir.path()), text);
}

// ---- pending tokens: recorded until revoked, never the current token, no duplicates ----

/// `FLY_CRED` (provider_ref `old-id`) with `pending_ref` set, when `pending` is not empty.
fn fly_cred_pending(pending: &str) -> String {
    let cred = FLY_CRED.replace("REF", "old-id");
    if pending.is_empty() {
        return cred;
    }
    cred.replace(
        r#"rotation = { strategy = "auto" }"#,
        &format!(r#"rotation = {{ strategy = "auto", pending_ref = "{pending}" }}"#),
    )
}

/// `fly_cred_pending` with a second fly-secret storage in app `other`.
fn fly_two_apps(pending: &str) -> String {
    fly_cred_pending(pending).replace(
        r#"  { kind = "fly-secret", app = "myapp", key = "FLY_KEY" },"#,
        "  { kind = \"fly-secret\", app = \"myapp\", key = \"FLY_KEY\" },\n  { kind = \"fly-secret\", app = \"other\", key = \"FLY_KEY\" },",
    )
}

fn count(log: &[String], line: &str) -> usize {
    log.iter().filter(|l| *l == line).count()
}

#[test]
fn fly_partial_write_records_the_new_token_in_pending_ref() {
    let run = fly_case_with(
        &fly_two_apps(""),
        r#""secrets import") if [ "$5" = other ]; then cat > /dev/null; exit 1; fi; cat > '{t}/import.in';;"#,
        200,
        1,
    );
    assert_eq!(
        count(&run.log, "secrets import --stage -a myapp"),
        1,
        "{:?}",
        run.log
    );
    assert!(
        !run.log.iter().any(|l| l.starts_with("tokens revoke")),
        "both tokens stay live: {:?}",
        run.log
    );
    assert_eq!(
        run.after,
        run.text.replace(
            r#"rotation = { strategy = "auto" }"#,
            r#"rotation = { strategy = "auto", pending_ref = "new-fly-id" }"#
        ),
        "{}",
        run.after
    );
    let steps = run.json["human_steps"].to_string();
    assert!(steps.contains("partial:fly-deploy"), "{steps}");
    assert!(steps.contains("new-fly-id"), "{steps}");
}

#[test]
fn fly_partial_write_whose_record_fails_says_what_to_set() {
    // The first import breaks system.toml, so recording the new token's id fails.
    let run = fly_case_with(
        &fly_two_apps(""),
        r#""secrets import") cat > /dev/null; if [ "$5" = other ]; then exit 1; fi; echo '[[credential' >> '{d}/system.toml';;"#,
        200,
        1,
    );
    let items = run.json["items"].to_string();
    assert!(
        items.contains("recording it in system.toml failed"),
        "{items}"
    );
    assert!(
        items.contains(r#"set `pending_ref = \"new-fly-id\"` to its rotation"#),
        "{items}"
    );
    assert!(!items.contains("revokes it once the value"), "{items}");
    assert!(
        !run.log.iter().any(|l| l.starts_with("tokens revoke")),
        "{:?}",
        run.log
    );
}

#[test]
fn fly_rerun_revokes_the_pending_token_while_it_is_still_recorded() {
    let run = fly_case_with(
        &fly_cred_pending("tok-p"),
        r#""tokens revoke") if [ "$3" = tok-p ]; then cp '{d}/system.toml' '{t}/at-pending.toml'; fi;;"#,
        200,
        0,
    );
    let at = |l: &str| run.log.iter().position(|x| x == l);
    let (Some(p), Some(o)) = (at("tokens revoke tok-p"), at("tokens revoke old-id")) else {
        panic!("{:?}", run.log);
    };
    assert!(p < o, "old revoked last: {:?}", run.log);
    // Until the pending token is revoked, system.toml still names it.
    let at_pending = fs::read_to_string(run.tools.path().join("at-pending.toml")).unwrap();
    assert!(
        at_pending.contains(r#"pending_ref = "tok-p old-id""#),
        "{at_pending}"
    );
    assert!(
        at_pending.contains("provider_ref = \"token id new-fly-id\""),
        "{at_pending}"
    );
    assert!(!run.after.contains("pending_ref"), "{}", run.after);
    assert!(
        run.json["items"].to_string().contains("revoked tok-p"),
        "{}",
        run.json
    );
}

#[test]
fn an_old_token_that_cannot_be_revoked_is_recorded_in_pending_ref() {
    let run = fly_case_with(
        &fly_cred_pending(""),
        r#""tokens revoke") if [ "$3" = old-id ]; then exit 1; fi;;"#,
        200,
        1,
    );
    assert!(
        run.after.contains(r#"pending_ref = "old-id""#),
        "{}",
        run.after
    );
    assert!(
        run.after.contains("provider_ref = \"token id new-fly-id\""),
        "{}",
        run.after
    );
}

#[test]
fn a_pending_token_already_revoked_by_hand_is_dropped() {
    let run = fly_case_with(
        &fly_cred_pending("tok-p"),
        r#""tokens revoke") if [ "$3" = tok-p ]; then echo 'Error: token not found' >&2; exit 1; fi;;"#,
        200,
        0,
    );
    assert!(!run.after.contains("pending_ref"), "{}", run.after);
}

#[test]
fn a_pending_token_revoke_failing_with_another_not_found_stays_in_pending_ref() {
    let run = fly_case_with(
        &fly_cred_pending("tok-p"),
        r#""tokens revoke") if [ "$3" = tok-p ]; then echo 'Error: app not found' >&2; exit 1; fi;;"#,
        200,
        1,
    );
    assert!(run.after.contains("pending_ref"), "{}", run.after);
}

#[test]
fn a_pending_token_that_cannot_be_revoked_stays_in_pending_ref() {
    let run = fly_case_with(
        &fly_cred_pending("tok-p tok-q"),
        r#""tokens revoke") if [ "$3" = tok-p ]; then exit 1; fi;;"#,
        200,
        1,
    );
    assert_eq!(count(&run.log, "tokens revoke tok-q"), 1, "{:?}", run.log);
    assert_eq!(count(&run.log, "tokens revoke old-id"), 1, "{:?}", run.log);
    assert!(
        run.after
            .contains(r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#),
        "{}",
        run.after
    );
    assert!(
        run.json["human_steps"]
            .to_string()
            .contains("revoke-token:tok-p"),
        "{}",
        run.json
    );
}

#[test]
fn pending_ref_naming_the_current_token_or_twice_is_deduped() {
    // tok-1 is provider_ref (the current token): it is the old token, revoked once, last.
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-1 tok-p tok-p" }"#,
    )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[("DELETE /user/tokens/tok-p", 200, DELETED)]);
    let run = rotate(&api, dir.path(), "site-deploy", 0);
    let w = writes(&api);
    let n = |x: &str| w.iter().filter(|y| *y == x).count();
    assert_eq!(n("DELETE /user/tokens/tok-p"), 1, "{w:?}");
    assert_eq!(n(DEL_OLD), 1, "{w:?}");
    assert_eq!(w.last().map(String::as_str), Some(DEL_OLD), "{w:?}");
    let items = run.json["items"].to_string();
    assert!(!items.contains("revoking pending token tok-1"), "{items}");
    assert!(!read(dir.path()).contains("pending_ref"));
}

#[test]
fn partial_write_never_records_the_current_token_as_pending() {
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-1 tok-p tok-p" }"#,
    )]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_ENV, 500, "empty.json")]);
    rotate(&api, dir.path(), "site-deploy", 1);
    let after = read(dir.path());
    assert!(after.contains(r#"pending_ref = "tok-p new-id""#), "{after}");
}

#[test]
fn stamp_file_edits_the_named_file_only() {
    let text = system(&[CF_CRED, NPM_CRED]);
    let dir = tempfile::tempdir_in(common::tmpdir()).unwrap();
    fs::create_dir_all(dir.path().join("ops")).unwrap();
    let file = dir.path().join("ops/sys.toml");
    fs::write(&file, &text).unwrap();
    let r = stamp(
        dir.path(),
        &[
            "npm-publish",
            "--created",
            "2026-11-27",
            "--ref",
            "tok-9",
            "--file",
            "ops/sys.toml",
        ],
        0,
    );
    assert_eq!(r["items"][0]["action"], "update", "{r}");
    let after = fs::read_to_string(&file).unwrap();
    assert!(after.contains(r#"provider_ref = "tok-9""#), "{after}");
    assert!(after.contains(CF_CRED), "{after}");
    assert!(!dir.path().join("system.toml").exists());
    // An absolute --file works too; a missing one exits 3 and writes nothing.
    let abs = file.display().to_string();
    let again = stamp(
        dir.path(),
        &[
            "npm-publish",
            "--created",
            "2026-11-27",
            "--ref",
            "tok-9",
            "--file",
            &abs,
        ],
        0,
    );
    assert_eq!(again["items"][0]["action"], "ok", "{again}");
    stamp(
        dir.path(),
        &[
            "npm-publish",
            "--created",
            "2026-11-27",
            "--file",
            "nope.toml",
        ],
        3,
    );
    assert!(!dir.path().join("nope.toml").exists());
}

#[test]
fn a_refused_retry_of_an_unanswered_first_write_keeps_both_tokens() {
    let dir = repo(&system(&[CF_CRED]));
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_REPO, 0, "{}"), (PUT_REPO, 403, "{}")]);
    rotate(&api, dir.path(), "site-deploy", 1);
    let w = writes(&api);
    assert!(!w.iter().any(|x| x.starts_with("DELETE")), "{w:?}");
    assert!(read(dir.path()).contains(r#"pending_ref = "new-id""#));
}

// ---- the new token is recorded before anything can hold it ----

#[test]
fn the_new_token_is_recorded_before_the_first_storage_write() {
    // A hoist killed during the import or the deploy leaves this file behind.
    let cred = fly_cred_pending("tok-p").replace(
        r#"provider_ref = "old-id""#,
        r#"provider_ref = "deploy-name""#,
    );
    let run = fly_case_with(
        &cred,
        r#""tokens list") if [ -f '{t}/listed' ]; then echo '[{"id":"old-id","name":"deploy-name"},{"id":"new-fly-id","name":"deploy-name"}]'; else touch '{t}/listed'; echo '[{"id":"old-id","name":"deploy-name"}]'; fi;;
"secrets import") cat > /dev/null; cp '{d}/system.toml' '{t}/at-import';;"#,
        200,
        0,
    );
    let during = fs::read_to_string(run.tools.path().join("at-import")).unwrap();
    assert!(
        during.contains(r#"pending_ref = "tok-p new-fly-id""#),
        "{during}"
    );
    assert!(
        during.contains(r#"provider_ref = "token id old-id""#),
        "{during}"
    );
    assert!(!run.after.contains("pending_ref"), "{}", run.after);
    assert!(
        run.after
            .contains(r#"provider_ref = "token id new-fly-id""#),
        "{}",
        run.after
    );
    assert_eq!(count(&run.log, "tokens revoke tok-p"), 1, "{:?}", run.log);
    assert_eq!(count(&run.log, "tokens revoke new-fly-id"), 0);
}

#[test]
fn a_record_that_cannot_be_written_stops_before_any_storage() {
    let run = fly_case(
        r#""tokens create") echo '[[credential' >> '{d}/system.toml'; echo 'FlyV1 canary-fly-new-token';;"#,
        200,
        1,
    );
    assert!(
        !run.log.iter().any(|l| l.starts_with("secrets")),
        "{:?}",
        run.log
    );
    assert_eq!(count(&run.log, "tokens revoke new-fly-id"), 1);
    assert_eq!(count(&run.log, "tokens revoke old-id"), 0);
    let items = run.json["items"].to_string();
    assert!(items.contains("nothing was stored"), "{items}");
}

#[test]
fn a_refused_first_write_restores_the_record_byte_for_byte() {
    // Odd spacing and a duplicate: what the owner wrote comes back.
    let text = system(&[&CF_CRED
        .replace(
            r#"rotation = { strategy = "auto" }"#,
            r#"rotation = {strategy = "auto",   pending_ref = "tok-p tok-p"}"#,
        )
        .replace(r#"provider_ref = "tok-1""#, NAME_REF)]);
    let dir = repo(&text);
    let (_, key_json) = keypair();
    let api = cf_api(&key_json, &[(PUT_REPO, 422, "empty.json")]);
    rotate(&api, dir.path(), "site-deploy", 1);
    assert_eq!(writes(&api).last().map(String::as_str), Some(DEL_NEW));
    assert_eq!(read(dir.path()), text);
}

#[test]
fn a_new_token_that_cannot_be_revoked_stays_recorded() {
    let text = system(&[&CF_CRED.replace(
        r#"rotation = { strategy = "auto" }"#,
        r#"rotation = { strategy = "auto", pending_ref = "tok-p" }"#,
    )]);
    let (_, key_json) = keypair();
    // The write is refused, or the token fails its test.
    for over in [
        (PUT_REPO, 422, "empty.json"),
        (VERIFY, 200, "cloudflare/token_verify_inactive.json"),
    ] {
        let dir = repo(&text);
        let api = cf_api(&key_json, &[over, (DEL_NEW, 500, "empty.json")]);
        let run = rotate(&api, dir.path(), "site-deploy", 1);
        let after = read(dir.path());
        assert!(after.contains(r#"pending_ref = "tok-p new-id""#), "{after}");
        let steps = run.json["human_steps"].to_string();
        assert!(steps.contains("revoke-token:new-id"), "{steps}");
    }
}

// ---- a create that fails may still have made a token ----

#[test]
fn a_cloudflare_token_without_a_value_is_named_when_its_revoke_fails() {
    let no_value =
        r#"{"success":true,"errors":[],"messages":[],"result":{"id":"new-id","name":"n"}}"#;
    let (_, key_json) = keypair();
    for (status, live) in [(200, false), (500, true)] {
        let dir = repo(&system(&[CF_CRED]));
        let api = cf_api(
            &key_json,
            &[
                ("POST /user/tokens", 200, no_value),
                (DEL_NEW, status, DELETED),
            ],
        );
        let run = rotate(&api, dir.path(), "site-deploy", 1);
        let steps = run.json["human_steps"].to_string();
        assert_eq!(steps.contains("revoke-token:new-id"), live, "{steps}");
        assert_eq!(run.all.contains("new-id was revoked"), !live, "{}", run.all);
    }
}

#[test]
fn a_failed_fly_create_names_the_token_it_left_or_says_one_may_exist() {
    let listed = r#""tokens list") echo '[{"id":"old-id"}]';;"#;
    for create in [
        r#""tokens create") exit 1;;"#,
        r#""tokens create") echo;;"#,
        r#""tokens create") printf '\377';;"#,
    ] {
        let run = fly_case(create, 200, 1);
        let steps = run.json["human_steps"].to_string();
        assert!(steps.contains("revoke-token:new-fly-id"), "{steps}");
        assert!(run.json["items"].to_string().contains("new-fly-id"));
        assert_eq!(run.after, run.text);

        let run = fly_case(&format!("{listed}\n{create}"), 200, 1);
        let items = run.json["items"].to_string();
        assert!(items.contains("may exist"), "{items}");
        assert!(items.contains("fly tokens list -a myapp"), "{items}");
        assert_eq!(count(&run.log, "tokens revoke old-id"), 0);
    }
}

#[test]
fn a_failed_fly_deploy_shows_why_without_the_value() {
    let run = fly_case(
        r#""secrets import") cat > '{t}/import.in';;
"secrets deploy") cat '{t}/import.in' >&2; printf 'Error: health\n  checks failed\n' >&2; exit 1;;"#,
        200,
        1,
    );
    let items = run.json["items"].to_string();
    assert!(items.contains("Error: health checks failed"), "{items}");
    assert!(items.contains("FLY_KEY=[redacted]"), "{items}");
}
