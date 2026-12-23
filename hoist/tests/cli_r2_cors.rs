//! `[cloudflare.r2] cors_*` (spec §6.2): an app bucket with a browser CORS rule, planned,
//! checked and applied; without `retention_days` there is no lifecycle and no token.

mod common;

use common::{FakeApi, RouteSpec, fixture_repo, hoist};
use serde_json::{Value, json};

const TOML: &str =
    "[cloudflare.r2]\nbucket = \"app-files\"\ncors_origins = [\"https://app.example.com\"]\n";
const BUCKET: &str = "GET /accounts/acc/r2/buckets/app-files";
const CORS: &str = "GET /accounts/acc/r2/buckets/app-files/cors";
const PUT_CORS: &str = "PUT /accounts/acc/r2/buckets/app-files/cors";
const POST_BUCKET: &str = "POST /accounts/acc/r2/buckets";
const OK: &str = r#"{"success":true,"errors":[],"result":{}}"#;
const NOT_FOUND: &str =
    r#"{"success":false,"errors":[{"code":10006,"message":"nope"}],"result":null}"#;
const VERIFY: &str = "GET /user/tokens/verify";
const VERIFY_OK: &str = r#"{"success":true,"errors":[],"result":{"id":"t","status":"active"}}"#;

fn rule(origin: &str) -> Value {
    json!({"id": "hoist: cors", "allowed": {"origins": [origin], "methods": ["GET", "PUT", "HEAD"],
        "headers": ["content-type"]}, "maxAgeSeconds": 3600})
}

fn cors_body(rules: Vec<Value>) -> String {
    json!({"success": true, "errors": [], "result": {"rules": rules}}).to_string()
}

fn start(routes: &[(&str, u16, String)]) -> FakeApi {
    let specs: Vec<RouteSpec> = routes
        .iter()
        .map(|(k, s, b)| (*k, *s, b.as_str(), &[][..]))
        .collect();
    FakeApi::start(&specs)
}

fn go(api: &FakeApi, toml: &str, args: &[&str], code: i32) -> (Value, String) {
    let dir = fixture_repo("bare", "https://github.com/acme/x.git");
    std::fs::write(dir.path().join("hoist.toml"), toml).unwrap();
    let out = hoist()
        .current_dir(dir.path())
        .env("HOIST_CLOUDFLARE_API", api.url())
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_MAX_SLEEP_MS", "0")
        .env("CLOUDFLARE_API_TOKEN", "cf-test-token")
        .env("CLOUDFLARE_ACCOUNT_ID", "acc")
        .args(args)
        .args(["--area", "cloudflare", "--json"])
        .assert()
        .code(code)
        .get_output()
        .clone();
    let stdout = String::from_utf8(out.stdout).unwrap();
    (
        serde_json::from_str(&stdout).unwrap_or(Value::Null),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn kinds(r: &Value) -> Vec<String> {
    r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap().to_string())
        .collect()
}

fn item<'a>(r: &'a Value, kind: &str) -> &'a Value {
    r["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == kind)
        .unwrap()
}

#[test]
fn cors_only_bucket_has_no_lifecycle_or_token() {
    let api = start(&[
        (BUCKET, 200, OK.into()),
        (CORS, 200, cors_body(vec![rule("https://app.example.com")])),
    ]);
    let (r, _) = go(&api, TOML, &["check"], 0);
    assert_eq!(kinds(&r), ["r2_bucket", "r2_cors"]);
    assert_eq!(item(&r, "r2_cors")["action"], "ok");
    api.assert_only_get();
}

#[test]
fn a_different_origin_is_an_update() {
    let api = start(&[
        (BUCKET, 200, OK.into()),
        (CORS, 200, cors_body(vec![rule("https://old.example.com")])),
    ]);
    let (r, _) = go(&api, TOML, &["plan"], 0);
    let it = item(&r, "r2_cors");
    assert_eq!(it["action"], "update");
    assert!(it["reason"].as_str().unwrap().contains("origins differ"));
}

#[test]
fn apply_creates_the_bucket_and_puts_the_rule_keeping_foreign_rules() {
    let foreign = json!({"id": "other", "allowed": {"origins": ["*"], "methods": ["GET"]}});
    let api = start(&[
        (BUCKET, 404, NOT_FOUND.into()),
        (BUCKET, 200, OK.into()),
        (CORS, 200, cors_body(vec![foreign.clone()])),
        (
            CORS,
            200,
            cors_body(vec![foreign.clone(), rule("https://app.example.com")]),
        ),
        (VERIFY, 200, VERIFY_OK.into()),
        (POST_BUCKET, 200, OK.into()),
        (PUT_CORS, 200, OK.into()),
    ]);
    go(&api, TOML, &["apply", "--yes"], 0);
    let reqs = api.requests();
    let put = reqs.iter().find(|r| r.method == "PUT").expect("PUT cors");
    assert_eq!(put.path, "/accounts/acc/r2/buckets/app-files/cors");
    let body: Value = serde_json::from_str(put.body.as_deref().unwrap()).unwrap();
    assert_eq!(
        body["rules"],
        json!([foreign, rule("https://app.example.com")])
    );
}

#[test]
fn bad_cors_config_exits_3() {
    let api = start(&[]);
    for (toml, needle) in [
        (
            TOML.replace("https://app.example.com", "https://a.com/path"),
            "cors_origins",
        ),
        (
            format!("{TOML}cors_methods = [\"TRACE\"]\n"),
            "cors_methods",
        ),
        (
            "[cloudflare.r2]\nbucket = \"app-files\"\ncors_methods = [\"GET\"]\n".to_string(),
            "retention_days",
        ),
    ] {
        let (_, err) = go(&api, &toml, &["plan"], 3);
        assert!(err.contains(needle), "{needle}: {err}");
    }
}
