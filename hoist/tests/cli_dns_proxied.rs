//! `[cloudflare.dns] proxied = true` for a Fly origin (spec §6.3): proxied A/AAAA, the
//! `_acme-challenge` CNAME and the origin-lock Transform Rule. The lock value is never printed.

mod common;

use common::{FakeApi, RouteSpec, git_repo, hoist, stub};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::TempDir;

const SECRET: &str = "s3cr3t-lock-value";
const ZONE: &str = "GET /zones?name=example.com";
const HOST: &str = "GET /zones/z1/dns_records?name=app.example.com&page=1";
const ACME: &str = "GET /zones/z1/dns_records?name=_acme-challenge.app.example.com&page=1";
const RULES: &str = "GET /zones/z1/rulesets/phases/http_request_late_transform/entrypoint";
const TARGET: &str = "app.example.com.myapp.abc123.flydns.net";

const TOML: &str = r#"[cloudflare.dns]
zone = "example.com"
host = "app.example.com"
targets = "fly"
proxied = true
origin_lock_header = "X-Origin-Verify"
origin_lock_env = "ORIGIN_LOCK"
"#;

const FLY: &str = r#"case "$1" in
ips) echo '[{"Address":"203.0.113.7","Type":"v4"}]';;
certs) echo '{"DNSValidationHostname":"_acme-challenge.app.example.com.","DNSValidationTarget":"app.example.com.myapp.abc123.flydns.net."}';;
*) exit 7;;
esac"#;

fn repo(toml: &str) -> TempDir {
    let dir = git_repo();
    std::fs::write(dir.path().join("hoist.toml"), toml).unwrap();
    dir
}

fn list(records: Value) -> String {
    json!({"success": true, "errors": [], "messages": [], "result": records,
           "result_info": {"page": 1, "total_pages": 1}})
    .to_string()
}

fn rec(id: &str, ty: &str, name: &str, content: &str, proxied: bool) -> Value {
    json!({"id": id, "type": ty, "name": name, "content": content, "proxied": proxied, "ttl": 1})
}

fn start(routes: &[(&str, u16, String)]) -> FakeApi {
    let specs: Vec<RouteSpec> = routes
        .iter()
        .map(|(k, s, b)| (*k, *s, b.as_str(), &[][..]))
        .collect();
    FakeApi::start(&specs)
}

fn base(a: Value, acme: Value, rules: (u16, String)) -> Vec<(&'static str, u16, String)> {
    vec![
        (
            ZONE,
            200,
            list(json!([{"id": "z1", "name": "example.com"}])),
        ),
        (HOST, 200, list(a)),
        (ACME, 200, list(acme)),
        (RULES, rules.0, rules.1),
        (
            "GET /user/tokens/verify",
            200,
            r#"{"success":true,"result":{"status":"active"}}"#.to_string(),
        ),
    ]
}

fn run(api: &FakeApi, dir: &Path, fly: &Path, lock: bool, args: &[&str], code: i32) -> Value {
    let mut c = hoist();
    c.env("HOIST_CLOUDFLARE_API", api.url())
        .env("CLOUDFLARE_API_TOKEN", "cf-test-token")
        .env("HOIST_FLY", fly);
    if lock {
        c.env("ORIGIN_LOCK", SECRET);
    }
    let out = c
        .current_dir(dir)
        .args(args)
        .args(["--json", "--area", "cloudflare"])
        .assert()
        .code(code)
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains(SECRET) && !text.contains("cf-test-token"));
    serde_json::from_str(&text).unwrap()
}

fn item<'a>(r: &'a Value, key: &str) -> &'a Value {
    r["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "dns_record" && i["key"] == key)
        .unwrap_or_else(|| panic!("no {key} in {r:#}"))
}

fn config_error(toml: &str, needle: &str) {
    let dir = repo(toml);
    let err = hoist()
        .current_dir(dir.path())
        .args(["plan", "--area", "cloudflare"])
        .assert()
        .code(3)
        .get_output()
        .stderr
        .clone();
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains(needle), "{needle} not in {err}");
}

#[test]
fn proxied_needs_a_fly_origin() {
    config_error(
        r#"[cloudflare.dns]
zone = "example.com"
host = "app.example.com"
targets = ["203.0.113.7"]
proxied = true
"#,
        "targets = \"fly\"",
    );
}

#[test]
fn origin_lock_needs_proxied_and_both_keys() {
    config_error(
        &TOML.replace("proxied = true\n", ""),
        "need `proxied = true`",
    );
    config_error(
        &TOML.replace("origin_lock_env = \"ORIGIN_LOCK\"\n", ""),
        "together",
    );
    config_error(&TOML.replace("ORIGIN_LOCK\"", "a b\""), "env var name");
}

#[test]
fn plan_wants_proxied_records_acme_cname_and_the_lock_rule() {
    let dir = repo(TOML);
    let fly = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let fly = stub(fly.path(), "fly", FLY);
    let api = start(&base(
        json!([rec("r1", "A", "app.example.com", "203.0.113.7", false)]),
        json!([]),
        (404, "{}".into()),
    ));
    let r = run(&api, dir.path(), &fly, true, &["plan"], 0);
    api.assert_only_get();
    let a = item(&r, "app.example.com A 203.0.113.7");
    assert_eq!(a["action"], "drift");
    assert!(a["reason"].as_str().unwrap().contains("want proxied"));
    let acme = item(
        &r,
        &format!("_acme-challenge.app.example.com CNAME {TARGET}"),
    );
    assert_eq!(acme["action"], "create");
    assert_eq!(item(&r, "origin-lock app.example.com")["action"], "create");
}

#[test]
fn check_is_clean_when_everything_matches_without_the_secret() {
    let dir = repo(TOML);
    let fly = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let fly = stub(fly.path(), "fly", FLY);
    let rule = json!({"id": "x", "description": "hoist: origin lock", "enabled": true,
        "action": "rewrite", "expression": "(http.host eq \"app.example.com\")",
        "action_parameters": {"headers": {"X-Origin-Verify": {"operation": "set", "value": SECRET}}}});
    let rules = json!({"success": true, "result": {"rules": [rule]}}).to_string();
    let api = start(&base(
        json!([rec("r1", "A", "app.example.com", "203.0.113.7", true)]),
        json!([rec(
            "r2",
            "CNAME",
            "_acme-challenge.app.example.com",
            TARGET,
            false
        )]),
        (200, rules),
    ));
    let r = run(&api, dir.path(), &fly, false, &["check"], 0);
    let lock = item(&r, "origin-lock app.example.com");
    assert_eq!(lock["action"], "ok");
    assert!(
        lock["reason"]
            .as_str()
            .unwrap()
            .contains("value not compared")
    );
    // With the value in env and a changed live value: drift without printing either.
    let api = start(&base(
        json!([rec("r1", "A", "app.example.com", "203.0.113.7", true)]),
        json!([rec("r2", "CNAME", "_acme-challenge.app.example.com", TARGET, false)]),
        (
            200,
            json!({"success": true, "result": {"rules": [{"id": "x", "description": "hoist: origin lock", "enabled": true,
        "action": "rewrite", "expression": "(http.host eq \"app.example.com\")",
        "action_parameters": {"headers": {"X-Origin-Verify": {"operation": "set", "value": "old"}}}}]}})
            .to_string(),
        ),
    ));
    let r = run(&api, dir.path(), &fly, true, &["check"], 1);
    let lock = item(&r, "origin-lock app.example.com");
    assert_eq!(lock["action"], "update");
    assert!(lock["reason"].as_str().unwrap().contains("value differs"));
}

#[test]
fn missing_secret_with_a_missing_rule_is_a_human_step() {
    let dir = repo(TOML);
    let fly = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let fly = stub(fly.path(), "fly", FLY);
    let api = start(&base(
        json!([rec("r1", "A", "app.example.com", "203.0.113.7", true)]),
        json!([rec(
            "r2",
            "CNAME",
            "_acme-challenge.app.example.com",
            TARGET,
            false
        )]),
        (404, "{}".into()),
    ));
    let r = run(&api, dir.path(), &fly, false, &["check"], 2);
    assert_eq!(item(&r, "origin-lock app.example.com")["action"], "pending");
    assert!(
        r["human_steps"][0]["title"]
            .as_str()
            .unwrap()
            .contains("ORIGIN_LOCK")
    );
}

#[test]
fn apply_writes_proxied_records_acme_cname_and_the_rule() {
    let dir = repo(TOML);
    let fly = tempfile::tempdir_in(common::tmpdir()).unwrap();
    let fly = stub(fly.path(), "fly", FLY);
    let mut routes = base(json!([]), json!([]), (404, "{}".into()));
    routes.extend([
        ("POST /zones/z1/dns_records", 200, list(json!({}))),
        (
            "PUT /zones/z1/rulesets/phases/http_request_late_transform/entrypoint",
            200,
            json!({"success": true, "result": {}}).to_string(),
        ),
    ]);
    let api = start(&routes);
    run(&api, dir.path(), &fly, true, &["apply", "--yes"], 1);
    let w: Vec<_> = api
        .requests()
        .into_iter()
        .filter(|r| r.method != "GET")
        .map(|r| {
            (
                r.method,
                r.path,
                r.body.map(|b| serde_json::from_str::<Value>(&b).unwrap()),
            )
        })
        .collect();
    let has = |m: &str, b: Value| {
        assert!(
            w.iter()
                .any(|(wm, _, wb)| wm == m && wb.as_ref() == Some(&b)),
            "missing {m} {b} in {w:#?}"
        );
    };
    has(
        "POST",
        json!({"type": "A", "name": "app.example.com", "content": "203.0.113.7", "ttl": 1, "proxied": true}),
    );
    has(
        "POST",
        json!({"type": "CNAME", "name": "_acme-challenge.app.example.com", "content": TARGET, "ttl": 1, "proxied": false}),
    );
    has(
        "PUT",
        json!({"rules": [{"description": "hoist: origin lock", "enabled": true, "action": "rewrite",
            "expression": "(http.host eq \"app.example.com\")",
            "action_parameters": {"headers": {"X-Origin-Verify": {"operation": "set", "value": SECRET}}}}]}),
    );
}
