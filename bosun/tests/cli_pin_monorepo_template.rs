//! `bosun pin` rewrites the monorepo's `bosun/channel/...` setup-script template too.
mod common;

use common::bosun;
use common::npm::{Registry, repo};

#[test]
fn the_template_under_bosun_is_rewritten() {
    let d = repo();
    for rel in [
        "docs/setup-script.sh",
        "channel/pieces/core/files/docs/setup-script.sh.jinja",
    ] {
        let to = d.path().join("bosun").join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(d.path().join(rel), &to).unwrap();
    }
    let reg = Registry::start(
        &[
            ("splice", "0.4.0"),
            ("hoist", "0.4.1"),
            ("berth", "0.1.0"),
            ("bosun", "0.9.0"),
        ],
        None,
        None,
    );
    let out = bosun()
        .env("BOSUN_NPM_REGISTRY", &reg.base)
        .args(["-C", d.path().to_str().unwrap(), "pin", "--latest"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let tpl = std::fs::read_to_string(
        d.path()
            .join("bosun/channel/pieces/core/files/docs/setup-script.sh.jinja"),
    )
    .unwrap();
    assert!(tpl.contains("HOIST_VERSION=0.4.1\n"), "{tpl}");
    assert!(
        !d.path()
            .join("channel/pieces/core/files/docs/setup-script.sh.jinja")
            .exists()
    );
}
