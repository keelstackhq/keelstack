mod common;

use common::{FakeApi, RouteSpec, hoist};
use serde_json::Value;
use std::path::Path;

const SITE: &str = "https://github.com/acme/x.git";
const EMPTY: &str = "github/environments_empty.json";
const READ_BACK: &str = r#"{"total_count":3,"environments":[
  {"id":1,"name":"splice-bot","deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}},
  {"id":2,"name":"release-pr","deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}},
  {"id":3,"name":"release","protection_rules":[{"type":"required_reviewers","reviewers":[{"type":"User","reviewer":{"id":42,"login":"owner"}}]}],"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}]}"#;

/// The two workflow files of the pure Rust template, copied into a fresh repo.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let wf = dir.path().join(".github/workflows");
    std::fs::create_dir_all(&wf).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hull/template-rust/pieces/base/files/.github/workflows");
    for f in ["splice.yml", "release.yml"] {
        std::fs::copy(src.join(f), wf.join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
    }
    for args in [vec!["init", "-q"], vec!["remote", "add", "origin", SITE]] {
        common::git(dir.path(), &args);
    }
    dir
}

fn routes(envs: &[(&str, u16, &str)]) -> Vec<(String, u16, String)> {
    let mut r: Vec<(String, u16, String)> = vec![
        (
            "GET /repos/acme/x".into(),
            200,
            "github/repo_admin.json".into(),
        ),
        (
            "GET /repos/acme/x/rulesets".into(),
            200,
            "github/rulesets_list.json".into(),
        ),
        (
            "GET /repos/acme/x/rulesets/11".into(),
            200,
            "github/ruleset_ok.json".into(),
        ),
        (
            "GET /repos/acme/x/actions/permissions/workflow".into(),
            200,
            "github/actions_permissions.json".into(),
        ),
        (
            "GET /repos/acme/x/actions/secrets".into(),
            200,
            r#"{"total_count":0,"secrets":[]}"#.into(),
        ),
        (
            "GET /user".into(),
            200,
            r#"{"id":42,"login":"owner"}"#.into(),
        ),
        (
            "GET /@acme%2Flib".into(),
            200,
            r#"{"name":"@acme/lib"}"#.into(),
        ),
        (
            "GET /api/v1/crates/tool".into(),
            200,
            r#"{"crate":{}}"#.into(),
        ),
    ];
    for (k, s, b) in envs {
        r.push((k.to_string(), *s, b.to_string()));
    }
    r
}

fn start(r: &[(String, u16, String)]) -> FakeApi {
    let specs: Vec<RouteSpec> = r
        .iter()
        .map(|(k, s, b)| (k.as_str(), *s, b.as_str(), &[][..]))
        .collect();
    FakeApi::start(&specs)
}

fn run(api: &FakeApi, dir: &Path, args: &[&str], code: i32) -> Value {
    let out = hoist()
        .current_dir(dir)
        .env("HOIST_GITHUB_API", api.url())
        .env("HOIST_CLOUDFLARE_API", api.url())
        .env("HOIST_NPM_REGISTRY", api.url())
        .env("HOIST_CRATES_API", api.url())
        .env("GITHUB_TOKEN", "gh-test-token")
        .args(args)
        .assert()
        .code(code)
        .get_output()
        .clone();
    let stdout = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)))
}

fn item<'a>(report: &'a Value, kind: &str, key: &str) -> &'a Value {
    report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == kind && i["key"] == key)
        .unwrap_or_else(|| panic!("no {kind} {key} in {report}"))
}

#[test]
fn the_template_workflows_need_splice_bot_and_release_pr_and_apply_creates_them_on_main() {
    let dir = repo();
    let api = start(&routes(&[("GET /repos/acme/x/environments", 200, EMPTY)]));
    let report = run(&api, dir.path(), &["plan", "--json"], 0);
    for env in ["splice-bot", "release-pr", "release"] {
        let it = item(&report, "environment", env);
        assert_eq!(it["action"], "create", "{it}");
    }
    api.assert_only_get();

    // The first read sees no environment; the read-back after the writes sees all three,
    // each restricted to custom branch policies with the `main` policy in place.
    let mut r = routes(&[("GET /repos/acme/x/environments", 200, EMPTY)]);
    r.push((
        "GET /repos/acme/x/environments".into(),
        200,
        READ_BACK.into(),
    ));
    // Secrets and variables exist, so no human step is left and apply exits 0.
    r.retain(|(k, ..)| k != "GET /repos/acme/x/actions/secrets");
    let secrets = [
        "HOIST_RELEASE_APP_KEY",
        "HOIST_RELEASE_TOKEN",
        "SPLICE_APP_KEY",
        "SPLICE_BOT_TOKEN",
    ]
    .map(|n| format!(r#"{{"name":"{n}","updated_at":"2026-01-01T00:00:00Z"}}"#));
    r.push((
        "GET /repos/acme/x/actions/secrets".into(),
        200,
        format!(r#"{{"total_count":4,"secrets":[{}]}}"#, secrets.join(",")),
    ));
    let vars = [
        "HOIST_RELEASE",
        "HOIST_RELEASE_APP_CLIENT_ID",
        "SPLICE_APP_CLIENT_ID",
    ]
    .map(|n| format!(r#"{{"name":"{n}","value":"1"}}"#));
    r.push((
        "GET /repos/acme/x/actions/variables".into(),
        200,
        format!(r#"{{"total_count":3,"variables":[{}]}}"#, vars.join(",")),
    ));
    for env in ["splice-bot", "release-pr", "release"] {
        r.push((
            format!("GET /repos/acme/x/environments/{env}/deployment-branch-policies"),
            200,
            r#"{"total_count":1,"branch_policies":[{"id":1,"name":"main","type":"branch"}]}"#
                .into(),
        ));
        r.push((
            format!("PUT /repos/acme/x/environments/{env}"),
            200,
            "empty.json".into(),
        ));
        r.push((
            format!("POST /repos/acme/x/environments/{env}/deployment-branch-policies"),
            200,
            "empty.json".into(),
        ));
    }
    let api = start(&r);
    let _ = run(&api, dir.path(), &["apply", "--yes", "--json"], 0);
    for env in ["splice-bot", "release-pr", "release"] {
        let path = format!("/repos/acme/x/environments/{env}/deployment-branch-policies");
        let posted = api
            .requests()
            .into_iter()
            .find(|q| q.method == "POST" && q.path == path)
            .unwrap_or_else(|| panic!("no branch policy for {env}"));
        let body: Value = serde_json::from_str(posted.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["name"], "main", "{env}: {body}");
        let put = api
            .requests()
            .into_iter()
            .find(|q| q.method == "PUT" && q.path == format!("/repos/acme/x/environments/{env}"))
            .unwrap_or_else(|| panic!("no PUT for {env}"));
        let body: Value = serde_json::from_str(put.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body["deployment_branch_policy"]["custom_branch_policies"], true,
            "{env}: {body}"
        );
    }
}
