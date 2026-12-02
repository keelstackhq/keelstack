//! `bosun enforcement [--set local|github]` (spec §9, free-private mode): reads or writes
//! `[ci] enforcement` in `.bosun/bosun.toml` of the working tree. Offline and stable for tools
//! (keel) that set the mode and commit the file; it never commits, pushes or calls GitHub.
//! `local` is for private repos on GitHub Free: no rulesets, no environment protection, no
//! gate App or CI signer; bosun judges risk, verdict and approval itself and `bosun merge` merges.

use std::path::Path;

use serde_json::json;

use crate::config::{CONFIG_FILE, Config};
use crate::core::migrate::set_key;
use crate::ctx::Ctx;
use crate::output::{BosunError, CmdResult, Outcome};

/// The one-line comment above `enforcement = "local"` that points to the decision.
const LOCAL_NOTE: &str =
    "# free private repo, enforced locally (D-032); `bosun enforcement --set github` reverts";

/// Put `LOCAL_NOTE` right above `enforcement = "local"` (once).
fn explain_local(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for l in text.lines() {
        if l.trim() == "enforcement = \"local\"" && out.last().map(|p| p.trim()) != Some(LOCAL_NOTE)
        {
            out.push(LOCAL_NOTE);
        }
        out.push(l);
    }
    out.join("\n") + "\n"
}

pub fn run(dir: Option<&Path>, set: Option<&str>) -> CmdResult {
    let ctx = Ctx::load(dir)?;
    let path = ctx.dir.join(CONFIG_FILE);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut changed = false;
    if let Some(value) = set {
        let mut new = set_key(&old, "ci", "enforcement", &format!("\"{value}\""));
        if value == "local" {
            new = explain_local(&new);
        }
        if new != old {
            Config::parse(&new, CONFIG_FILE).map_err(|e| {
                BosunError::error(
                    format!(
                        "{CONFIG_FILE} would not parse with ci.enforcement = {value:?}: {}",
                        e.message
                    ),
                    format!("{}; nothing was written", e.fix),
                )
            })?;
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&path, &new).map_err(|e| {
                BosunError::error(
                    format!("cannot write {CONFIG_FILE}: {e}"),
                    "check the file permissions, then rerun",
                )
            })?;
            changed = true;
        }
    }
    let cfg = Config::parse(
        &std::fs::read_to_string(&path).unwrap_or_default(),
        CONFIG_FILE,
    )?;
    let local = cfg.free_private();
    Ok(Outcome::data(json!({
        "enforcement": if local { "local" } else { "github" },
        "changed": changed,
        "file": CONFIG_FILE,
    })))
}
