//! `bosun pin` finds the monorepo's `bosun/docs/setup-script.sh` when `docs/setup-script.sh` is absent.
mod common;

use common::npm::{Registry, repo};
use common::{bosun, one_object};

#[test]
fn check_reads_the_setup_script_under_bosun() {
    let d = repo();
    let (from, to) = (
        d.path().join("docs/setup-script.sh"),
        d.path().join("bosun/docs/setup-script.sh"),
    );
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(from, to).unwrap();
    let reg = Registry::start(
        &[
            ("splice", "0.4.0"),
            ("hoist", "0.4.1"),
            ("berth", "0.1.0"),
            ("bosun", "0.9.2"),
        ],
        None,
        None,
    );
    let out = bosun()
        .env("BOSUN_NPM_REGISTRY", &reg.base)
        .args([
            "-C",
            d.path().to_str().unwrap(),
            "pin",
            "--latest",
            "--check",
        ])
        .output()
        .unwrap();
    let v = one_object(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{v}");
    assert!(v["data"]["behind"].is_array(), "{v}");
}
