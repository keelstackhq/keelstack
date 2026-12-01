//! The free-private mode (`[ci] enforcement = "local"`, spec §9): a private repo on GitHub Free
//! has no rulesets, no environment protection and no auto-merge. What cannot work is skipped and
//! reported as `data.skipped` (`[{step, reason}]`), never as an error.

use serde_json::{Value, json};

use crate::app::default_ref;
use crate::config::{CONFIG_FILE, Config};
use crate::github::Github;
use crate::output::BosunError;

pub const GATE_APP: (&str, &str) = (
    "gate-app",
    "the gate App needs environments and rulesets, which a private repo on GitHub Free does not enforce",
);
pub const CI_SIGNER: (&str, &str) = (
    "ci-signer",
    "the CI signer key would sit in a protected environment; bosun judges and signs through the orchestrator instead",
);
pub const ENV_SECRETS: (&str, &str) = (
    "environment-secrets",
    "an environment without protection rules hands its secrets to any branch's workflow: none is created or sealed",
);
pub const RULESETS: (&str, &str) = (
    "rulesets",
    "rulesets and branch protection are not enforced on a private repo on GitHub Free: hoist apply is not run",
);
pub const AUTO_MERGE: (&str, &str) = (
    "auto-merge",
    "auto-merge needs branch protection: the orchestrator runs `bosun merge <pr>` after bosun's own gates",
);

/// `data.skipped` for these steps.
pub fn skipped(steps: &[(&str, &str)]) -> Value {
    Value::Array(
        steps
            .iter()
            .map(|(step, reason)| json!({"step": step, "reason": reason}))
            .collect(),
    )
}

/// Whether the repo is in the free-private mode: its checkout or its default branch says so.
/// Either one is enough to refuse (the safe side for secrets).
pub fn active(cfg: &Config, gh: &dyn Github) -> Result<bool, BosunError> {
    if cfg.free_private() {
        return Ok(true);
    }
    let text = gh.file_at(CONFIG_FILE, &default_ref(gh)?)?;
    Ok(text
        .and_then(|t| Config::parse(&t, CONFIG_FILE).ok())
        .is_some_and(|c| c.free_private()))
}
