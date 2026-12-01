//! E13: the channel's setup script (and bosun's own copy) pin splice, hoist and berth at the
//! current lockstep release (the workspace version), not the previous one.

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

#[test]
fn setup_scripts_pin_the_tools_at_the_workspace_version() {
    let v = workspace_version();
    for rel in [
        "channel/pieces/core/files/docs/setup-script.sh.jinja",
        "docs/setup-script.sh",
    ] {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap();
        for tool in ["SPLICE", "HOIST", "BERTH"] {
            let want = format!("{tool}_VERSION={v}");
            assert!(
                text.lines().any(|l| l == want),
                "{rel}: expected a line {want:?}; move the pin and its npm integrity sums together"
            );
        }
    }
}
