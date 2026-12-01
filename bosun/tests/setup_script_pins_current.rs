//! E13: the channel's setup script (and bosun's own copy) pin splice, hoist and berth at a
//! released version no newer than the workspace version. A release PR raises the workspace
//! version before that release exists (no npm integrity sums, no tag yet), so the pins may trail
//! by one release; they move after it (`docs/releasing.md`, step 5).

use std::fs;
use std::path::Path;

fn workspace_version() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let text = fs::read_to_string(root).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    doc["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_string()
}

fn ver(v: &str) -> Vec<u64> {
    v.split('.').map(|n| n.parse().unwrap()).collect()
}

#[test]
fn setup_scripts_pin_the_tools_at_the_workspace_version() {
    let v = workspace_version();
    for rel in [
        "channel/pieces/core/files/docs/setup-script.sh.jinja",
        "docs/setup-script.sh",
    ] {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap();
        for tool in ["SPLICE", "HOIST", "BERTH"] {
            let prefix = format!("{tool}_VERSION=");
            let pin = text
                .lines()
                .find_map(|l| l.strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{rel}: no {prefix} line"));
            assert!(
                ver(pin) <= ver(&v),
                "{rel}: {tool}_VERSION={pin} is newer than the workspace {v}; move the pin and its npm integrity sums together"
            );
        }
    }
}
