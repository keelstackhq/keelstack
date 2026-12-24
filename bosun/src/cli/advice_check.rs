//! `bosun advice check`: reads git, the files, the metrics and the PR body; the logic is in
//! `core::advice::check`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use super::AdviceCheckArgs;
use super::advice::{load_config, load_runtime, tracked};
use crate::core::advice::check::{Input, Item, check};
use crate::output::{BosunError, CmdResult, Outcome};

/// `dir` is where bosun was started: relative `--metrics` and `--pr-body` paths start there.
pub fn run(dir: &Path, root: &Path, args: &AdviceCheckArgs) -> CmdResult {
    let index = load_runtime(root)?;
    let config = load_config(root)?;
    let tracked = tracked(root)?;
    let metrics = args
        .metrics
        .as_ref()
        .map(|p| read_metrics(&dir.join(p)))
        .transpose()?;
    let body = args
        .pr_body
        .as_ref()
        .map(|p| read_arg(&dir.join(p)))
        .transpose()?;
    let changed = match (&args.base, &body) {
        (None, None) => None,
        (base, _) => Some(changed_paths(
            root,
            base.as_deref().unwrap_or("origin/main"),
        )?),
    };
    let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    // Only regular files inside the repo: a tracked symlink cannot lead a CI job elsewhere.
    let read = |path: &str| {
        let real = real_root.join(path).canonicalize().ok()?;
        if !real.starts_with(&real_root) || !real.is_file() {
            return None;
        }
        let bytes = std::fs::read(real).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let today = crate::time::Timestamp::now().0.div_euclid(86_400);
    let report = check(&Input {
        index: &index,
        config: &config,
        tracked: &tracked,
        read: &read,
        metrics: metrics.as_ref(),
        pr_body: body.as_deref(),
        changed: changed.as_deref(),
        today,
    });
    let line = |label: &str, i: &Item| eprintln!("{label} {}: {} [{}]", i.rule, i.detail, i.text);
    report.failed.items.iter().for_each(|i| line("FAIL", i));
    report.waived.items.iter().for_each(|i| line("WAIVED", i));
    eprintln!(
        "advice check: {} failed, {} waived, {} skipped, {} passed",
        report.failed.count, report.waived.count, report.skipped.count, report.passed.count
    );
    let failed = report.failed.count;
    let data = json!(report);
    if failed > 0 {
        return Err(BosunError::error(
            format!("{failed} advice checks failed"),
            "fix what `data.failed` names, or record a waiver with reason and expiry in \
             .bosun/advice.toml",
        )
        .with_data(data));
    }
    Ok(Outcome::data(data))
}

fn read_arg(path: &Path) -> Result<String, BosunError> {
    std::fs::read_to_string(path).map_err(|e| {
        BosunError::error(
            format!("cannot read {}: {e}", path.display()),
            "name an existing file",
        )
    })
}

fn read_metrics(path: &Path) -> Result<BTreeMap<String, f64>, BosunError> {
    serde_json::from_str(&read_arg(path)?).map_err(|e| {
        BosunError::error(
            format!("{}: {e}", path.display()),
            "write one JSON object {\"<metric>\": <number>}",
        )
    })
}

fn changed_paths(root: &Path, base: &str) -> Result<Vec<String>, BosunError> {
    let range = format!("{base}...HEAD");
    let out = crate::gates::git(
        root,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            "--end-of-options",
            &range,
        ],
    )?;
    Ok(out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}
