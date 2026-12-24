//! The `cells.toml` model (spec §18.2). Unknown keys are an error (exit 3), as in system.toml.

use crate::error::HoistError;
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

pub const FILE: &str = "cells.toml";

/// Waves when `waves` is absent: cheapest and least risky first.
pub const DEFAULT_WAVES: [&str; 4] = ["staging", "trial", "shared", "dedicated"];
pub const DEFAULT_TIMEOUT_SECS: u64 = 300;
pub const DEFAULT_INTERVAL_SECS: u64 = 5;
pub const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 900;

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]*$").unwrap());
static DIGEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^sha256:[0-9a-f]{64}$").unwrap());
static HOLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([A-Za-z_]*)\}").unwrap());

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellsFile {
    pub version: u32,
    /// Registry path without tag or digest; `{image}` is `<image>@<digest>`. Required by `fly`.
    pub image: Option<String>,
    /// Wave order (default: staging, trial, shared, dedicated).
    pub waves: Option<Vec<String>>,
    #[serde(rename = "cell", default)]
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    Fly,
    Command,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub name: String,
    pub wave: String,
    pub driver: DriverKind,
    pub health_url: String,
    /// The health body must contain this text (`{digest}` and `{cell}` are replaced); absent:
    /// any 2xx is healthy.
    pub health_contains: Option<String>,
    pub health_timeout_secs: Option<u64>,
    pub health_interval_secs: Option<u64>,
    /// Deadline of one `deploy`, `rollback` or `current` command (default 900).
    pub command_timeout_secs: Option<u64>,
    pub fly: Option<FlyParams>,
    pub command: Option<CommandParams>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlyParams {
    pub app: String,
    pub config: Option<String>,
}

/// Argument vectors, never shell strings. Placeholders: `{image}`, `{digest}`, `{cell}`; in
/// `rollback` also `{previous}` (`{image}` is the previous image there).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandParams {
    pub deploy: Vec<String>,
    pub rollback: Vec<String>,
    /// Prints the image the cell runs now on stdout (last non-empty line).
    pub current: Option<Vec<String>>,
}

fn err(file: &str, message: impl Into<String>) -> HoistError {
    HoistError::Config {
        file: file.to_string(),
        message: message.into(),
    }
}

/// Whether `d` is a `sha256:<64 hex>` image digest.
pub fn valid_digest(d: &str) -> bool {
    DIGEST.is_match(d)
}

impl Cell {
    /// How long one `deploy`, `rollback` or `current` command may run.
    pub fn command_deadline(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.command_timeout_secs
                .unwrap_or(DEFAULT_COMMAND_TIMEOUT_SECS),
        )
    }
    pub fn timeout(&self) -> u64 {
        self.health_timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)
    }
    pub fn interval(&self) -> u64 {
        self.health_interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS)
    }
}

impl CellsFile {
    pub fn load(path: &Path) -> Result<CellsFile, HoistError> {
        let file = path.display().to_string();
        let text = std::fs::read_to_string(path).map_err(|e| {
            err(
                &file,
                format!("cannot read ({e}); see hoist/examples/cells.toml"),
            )
        })?;
        CellsFile::parse(&text, &file)
    }

    pub fn parse(text: &str, file: &str) -> Result<CellsFile, HoistError> {
        let f: CellsFile = toml::from_str(text).map_err(|e| err(file, e.message().to_string()))?;
        f.validate(file)?;
        Ok(f)
    }

    pub fn wave_order(&self) -> Vec<String> {
        self.waves
            .clone()
            .unwrap_or_else(|| DEFAULT_WAVES.iter().map(|s| s.to_string()).collect())
    }

    /// Cells in wave order; inside a wave, in file order.
    pub fn ordered(&self) -> Vec<&Cell> {
        let order = self.wave_order();
        let mut v: Vec<&Cell> = self.cells.iter().collect();
        v.sort_by_key(|c| order.iter().position(|w| *w == c.wave));
        v
    }

    fn validate(&self, file: &str) -> Result<(), HoistError> {
        if self.version != 1 {
            return Err(err(
                file,
                format!("`version` must be 1, not {}", self.version),
            ));
        }
        if self.cells.is_empty() {
            return Err(err(file, "no `[[cell]]`; list at least one cell"));
        }
        let order = self.wave_order();
        for w in &order {
            if !ID.is_match(w) {
                return Err(err(
                    file,
                    format!("wave `{w}` must match [a-z0-9][a-z0-9._-]*"),
                ));
            }
        }
        let mut seen = BTreeSet::new();
        for c in &self.cells {
            let n = &c.name;
            if !ID.is_match(n) {
                return Err(err(
                    file,
                    format!("cell name `{n}` must match [a-z0-9][a-z0-9._-]*"),
                ));
            }
            if !seen.insert(n.clone()) {
                return Err(err(file, format!("cell `{n}` is listed twice")));
            }
            if !order.contains(&c.wave) {
                return Err(err(
                    file,
                    format!(
                        "cell `{n}`: wave `{}` is not in `waves` ({})",
                        c.wave,
                        order.join(", ")
                    ),
                ));
            }
            if !(c.health_url.starts_with("https://") || c.health_url.starts_with("http://")) {
                return Err(err(
                    file,
                    format!("cell `{n}`: `health_url` must be http(s)"),
                ));
            }
            if c.timeout() == 0 || c.interval() == 0 {
                return Err(err(
                    file,
                    format!("cell `{n}`: health timeout and interval must be > 0"),
                ));
            }
            if c.command_timeout_secs == Some(0) {
                return Err(err(
                    file,
                    format!("cell `{n}`: `command_timeout_secs` must be > 0"),
                ));
            }
            if let Some(t) = &c.health_contains {
                holes(
                    file,
                    n,
                    "health_contains",
                    std::slice::from_ref(t),
                    &["digest", "cell"],
                )?;
            }
            self.validate_driver(file, c)?;
        }
        Ok(())
    }

    fn validate_driver(&self, file: &str, c: &Cell) -> Result<(), HoistError> {
        let n = &c.name;
        match c.driver {
            DriverKind::Fly => {
                let Some(f) = &c.fly else {
                    return Err(err(
                        file,
                        format!("cell `{n}`: driver `fly` needs a `[cell.fly]` table with `app`"),
                    ));
                };
                if c.command.is_some() {
                    return Err(err(
                        file,
                        format!("cell `{n}`: driver `fly` takes no `[cell.command]`"),
                    ));
                }
                if !crate::fly::valid_app(&f.app) {
                    return Err(err(
                        file,
                        format!("cell `{n}`: fly app `{}` is not a valid app name", f.app),
                    ));
                }
                if f.config
                    .as_deref()
                    .is_some_and(|p| p.is_empty() || p.starts_with('-'))
                {
                    return Err(err(
                        file,
                        format!("cell `{n}`: fly `config` must be a path, not a flag"),
                    ));
                }
                if self.image.is_none() {
                    return Err(err(
                        file,
                        "driver `fly` needs a top-level `image` (registry path without tag)",
                    ));
                }
            }
            DriverKind::Command => {
                let Some(p) = &c.command else {
                    return Err(err(
                        file,
                        format!(
                            "cell `{n}`: driver `command` needs a `[cell.command]` table with `deploy` and `rollback`"
                        ),
                    ));
                };
                if c.fly.is_some() {
                    return Err(err(
                        file,
                        format!("cell `{n}`: driver `command` takes no `[cell.fly]`"),
                    ));
                }
                if p.deploy.is_empty()
                    || p.rollback.is_empty()
                    || p.current.as_ref().is_some_and(Vec::is_empty)
                {
                    return Err(err(
                        file,
                        format!("cell `{n}`: command argument lists must not be empty"),
                    ));
                }
                holes(file, n, "deploy", &p.deploy, &["image", "digest", "cell"])?;
                holes(
                    file,
                    n,
                    "rollback",
                    &p.rollback,
                    &["image", "digest", "cell", "previous"],
                )?;
                if let Some(cur) = &p.current {
                    holes(file, n, "current", cur, &["cell"])?;
                } else if let Some(hole) = ["{previous}", "{image}"]
                    .into_iter()
                    .find(|h| p.rollback.iter().any(|a| a.contains(h)))
                {
                    return Err(err(
                        file,
                        format!(
                            "cell `{n}`: `rollback` uses {hole} but there is no `current` command to learn it"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

fn holes(
    file: &str,
    cell: &str,
    key: &str,
    args: &[String],
    ok: &[&str],
) -> Result<(), HoistError> {
    for a in args {
        for h in HOLE.captures_iter(a) {
            if !ok.contains(&&h[1]) {
                return Err(err(
                    file,
                    format!(
                        "cell `{cell}`: `{key}` has unknown placeholder `{{{}}}` (allowed: {})",
                        &h[1],
                        ok.join(", ")
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Replace `{name}` placeholders.
pub fn subst(arg: &str, vars: &[(&str, &str)]) -> String {
    let mut s = arg.to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}
