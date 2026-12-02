//! `bosun enforcement`: the machine-readable switch of the free-private mode (`[ci] enforcement`
//! in .bosun/bosun.toml). Offline; keel calls it and commits the file.
mod common;

use common::{bosun, one_object};
use serde_json::Value;

fn run(dir: &std::path::Path, args: &[&str]) -> (i32, Value) {
    let out = bosun().arg("-C").arg(dir).args(args).output().unwrap();
    (out.status.code().unwrap(), one_object(&out.stdout))
}

fn toml_of(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join(".bosun/bosun.toml")).unwrap_or_default()
}

#[test]
fn reports_github_by_default_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let (code, v) = run(dir.path(), &["enforcement"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["enforcement"], "github", "{v}");
    assert_eq!(v["data"]["changed"], false);
    assert!(!dir.path().join(".bosun/bosun.toml").exists());
}

#[test]
fn set_local_writes_the_key_keeps_the_rest_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(
        dir.path().join(".bosun/bosun.toml"),
        "# mine\n[mode]\nname = \"steady\"\n",
    )
    .unwrap();
    let (code, v) = run(dir.path(), &["enforcement", "--set", "local"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["enforcement"], "local");
    assert_eq!(v["data"]["changed"], true);
    assert_eq!(v["data"]["file"], ".bosun/bosun.toml");
    let t = toml_of(dir.path());
    assert!(
        t.contains("# mine") && t.contains("name = \"steady\""),
        "{t}"
    );
    assert!(
        t.contains("[ci]\n# free private repo, enforced locally (D-032); `bosun enforcement --set github` reverts\nenforcement = \"local\""),
        "{t}"
    );
    let (_, again) = run(dir.path(), &["enforcement", "--set", "local"]);
    assert_eq!(again["data"]["changed"], false, "{again}");
    assert_eq!(toml_of(dir.path()), t);
    let (_, back) = run(dir.path(), &["enforcement", "--set", "github"]);
    assert_eq!(back["data"]["enforcement"], "github");
    assert!(toml_of(dir.path()).contains("enforcement = \"github\""));
}

#[test]
fn a_bad_value_is_a_usage_error_and_an_invalid_config_is_not_touched() {
    let dir = tempfile::tempdir().unwrap();
    let (code, _) = run(dir.path(), &["enforcement", "--set", "remote"]);
    assert_eq!(code, 2);
    std::fs::create_dir_all(dir.path().join(".bosun")).unwrap();
    std::fs::write(
        dir.path().join(".bosun/bosun.toml"),
        "[checks]\nmode = \"checks\"\napp_id = 7\napp_slug = \"x\"\n",
    )
    .unwrap();
    let before = toml_of(dir.path());
    let (code, v) = run(dir.path(), &["enforcement", "--set", "local"]);
    assert_eq!(code, 1, "{v}");
    assert!(!v["error"]["fix"].as_str().unwrap().is_empty());
    assert_eq!(toml_of(dir.path()), before);
}
