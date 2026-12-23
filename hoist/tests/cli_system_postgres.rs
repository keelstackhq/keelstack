//! `[[postgres]]` in system.toml: `system check --live` reads Fly Managed Postgres names only
//! (`fly mpg list|databases list|users list --json`, `fly secrets list --json`), spec §17.5.

mod common;

use common::hoist;
use serde_json::Value;
use std::fs;
use std::path::Path;

const TOKEN: &str = "fly-canary-token-123";

const SYSTEM: &str = r#"version = 1

[system]
name = "acme/app"
owner = "alice"

[[postgres]]
cluster = "acme-db"
org = "acme"
app = "myapp"
databases = ["app_staging", "app_production"]
roles = ["co_owner", "co_app", "co_system"]
"#;

/// A `fly` that logs argv, needs FLY_API_TOKEN in env and answers the four read-only lists.
fn stub(dbs: &str, users: &str, secrets: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(common::tmpdir()).unwrap();
    fs::write(
        dir.path().join("mpg.out"),
        r#"[{"id":"cl_1","name":"acme-db"},{"id":"cl_2","name":"other"}]"#,
    )
    .unwrap();
    fs::write(dir.path().join("dbs.out"), dbs).unwrap();
    fs::write(dir.path().join("users.out"), users).unwrap();
    fs::write(dir.path().join("secrets.out"), secrets).unwrap();
    let body = format!(
        "#!/bin/sh\ncd '{d}'\necho \"$@\" >> argv.log\n\
         [ -n \"$FLY_API_TOKEN\" ] || exit 9\n\
         case \"$1 $2 $3\" in\n\
         \"mpg list --org\") cat mpg.out;;\n\
         \"mpg databases list\") cat dbs.out;;\n\
         \"mpg users list\") cat users.out;;\n\
         \"secrets list -a\") cat secrets.out;;\n\
         *) exit 7;;\nesac\n",
        d = dir.path().display()
    );
    common::write_script(&dir.path().join("fly"), body.as_bytes(), 0o755);
    dir
}

fn run(stub: &Path, code: i32) -> Value {
    let repo = tempfile::tempdir_in(common::tmpdir()).unwrap();
    fs::write(repo.path().join("system.toml"), SYSTEM).unwrap();
    let out = hoist()
        .env("HOIST_NOW", "2026-12-01")
        .env("HOIST_FLY", stub.join("fly"))
        .env("FLY_API_TOKEN", TOKEN)
        .arg("-C")
        .arg(repo.path())
        .args(["system", "check", "--live", "--json"])
        .assert()
        .code(code)
        .get_output()
        .clone();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains(TOKEN));
    for l in fs::read_to_string(stub.join("argv.log")).unwrap().lines() {
        assert!(l.contains("list"), "read-only only: {l}");
    }
    serde_json::from_str(&text).unwrap()
}

fn pg<'a>(r: &'a Value, key: &str) -> &'a Value {
    r["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "postgres" && i["key"] == key)
        .unwrap_or_else(|| panic!("no postgres {key} in {r:#}"))
}

#[test]
fn everything_present_is_clean() {
    let d = stub(
        r#"[{"name":"app_staging"},{"name":"app_production"},{"name":"postgres"}]"#,
        r#"[{"name":"co_owner"},{"name":"co_app"},{"name":"co_system"}]"#,
        r#"[{"name":"DATABASE_URL"},{"name":"DATABASE_DIRECT_URL"}]"#,
    );
    let r = run(d.path(), 0);
    assert_eq!(pg(&r, "acme-db")["action"], "ok");
    assert_eq!(pg(&r, "acme-db/database:app_staging")["action"], "ok");
    assert_eq!(pg(&r, "acme-db/role:co_system")["action"], "ok");
    assert_eq!(pg(&r, "acme-db/secret:DATABASE_DIRECT_URL")["action"], "ok");
}

#[test]
fn missing_pieces_are_human_steps_exit_2() {
    let d = stub(
        r#"[{"name":"app_staging"}]"#,
        r#"[{"name":"co_owner"},{"name":"co_app"}]"#,
        r#"[{"name":"DATABASE_URL"}]"#,
    );
    let r = run(d.path(), 2);
    assert_eq!(
        pg(&r, "acme-db/database:app_production")["action"],
        "pending"
    );
    assert_eq!(pg(&r, "acme-db/role:co_system")["action"], "pending");
    assert_eq!(
        pg(&r, "acme-db/secret:DATABASE_DIRECT_URL")["action"],
        "pending"
    );
    let steps = r["human_steps"].as_array().unwrap();
    assert!(
        steps
            .iter()
            .any(|s| s["title"].as_str().unwrap().contains("co_system"))
    );
}

#[test]
fn missing_cluster_is_one_pending_item() {
    let d = stub("[]", "[]", "[]");
    fs::write(d.path().join("mpg.out"), "[]").unwrap();
    let r = run(d.path(), 2);
    assert_eq!(pg(&r, "acme-db")["action"], "pending");
}
